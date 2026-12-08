//! Decides which files in a synced folder are skipped.
//!
//! Rules use `.gitignore` syntax. Precedence, highest first:
//!   1. `.offsiteignore` files inside the folder, nearest to the file first
//!      (a `.gibackupignore` left from before the rename still counts; the
//!      new file's lines win where the two disagree)
//!   2. the global ignore file
//!   3. built-in defaults, and `target/` folders that are Rust build output
//!      (they hold a `CACHEDIR.TAG` file or sit beside a `Cargo.toml`)
//!
//! As in git, a file inside an ignored folder cannot be re-included, because
//! ignored folders are not entered.

use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use ignore::Match;
use serde::Serialize;

use crate::{bail, Result};

pub const IGNORE_FILE: &str = ".offsiteignore";
/// The ignore file's name before the rename to Offsite.
pub const OLD_IGNORE_FILE: &str = ".gibackupignore";

/// Built-in rules: system clutter and folders that can be rebuilt. `.git/`
/// is not among them: unpushed history cannot be rebuilt.
pub const DEFAULTS: &[&str] = &[
    ".DS_Store",
    "._*",
    ".Spotlight-V100/",
    ".Trashes/",
    ".fseventsd/",
    ".TemporaryItems/",
    "*.tmp",
    "*.swp",
    "~$*",
    "node_modules*/",
    "__pycache__/",
    ".venv*/",
    ".cache/",
    "DerivedData/",
    "**/.claude/worktrees/",
    ".worktrees/",
    "Pods/",
    ".build/",
    ".swiftpm/",
    ".gradle/",
    ".dart_tool/",
    ".next/",
    ".nuxt/",
    ".expo/",
    ".turbo/",
    ".pytest_cache/",
    ".mypy_cache/",
    ".ruff_cache/",
    ".tox/",
    "*.noindex/",
];

/// A folder named `target` is skipped by default only when it is a build
/// folder: it holds a `CACHEDIR.TAG` file, or a `Cargo.toml` sits beside it.
pub fn is_build_target(dir: &Path) -> bool {
    dir.file_name().is_some_and(|n| n == "target")
        && (dir.join("CACHEDIR.TAG").is_file() || dir.parent().is_some_and(|p| p.join("Cargo.toml").is_file()))
}

/// The text a new global ignore file starts with. It lists the built-in rules.
pub fn template() -> String {
    let mut defaults = String::new();
    let mut line = String::from("#  ");
    for rule in DEFAULTS {
        if line.len() + rule.len() > 76 {
            defaults.push_str(line.trim_end());
            defaults.push('\n');
            line = String::from("#  ");
        }
        line.push(' ');
        line.push_str(rule);
    }
    defaults.push_str(line.trim_end());
    format!(
        "\
# Files and folders that Offsite skips in every item.
# Same rules as a .gitignore file: one pattern per line, # starts a comment,
# a trailing / means a folder, ! brings something back.
#
# A pattern with a slash at the start or in the middle (such as build/out/)
# only matches from the item's top folder. Write **/build/out/ to match it at
# any depth. A pattern without such a slash (*.iso, out/) matches at any depth.
#
# A file named .offsiteignore inside a synced folder works the same way for
# that folder only, and wins over this one.
#
# Already skipped without listing them here (bring one back with !, e.g.
# !Pods/):
{defaults}
#   and target/ when it holds a CACHEDIR.TAG file or sits beside Cargo.toml.
# .git/ folders are backed up: unpushed history cannot be rebuilt. To skip
# them anyway, add the line .git/
#
# Examples:
# *.iso
# Downloads/
"
    )
}

/// Relative path -> (size in bytes, modification time in nanoseconds).
pub type Files = BTreeMap<String, (u64, i64)>;

#[derive(Debug, Default)]
pub struct Scan {
    pub files: Files,
    pub ignored: u64,
    pub skipped_links: u64,
    pub unreadable: u64,
}

impl Scan {
    pub fn total_bytes(&self) -> u64 {
        self.files.values().map(|(size, _)| size).sum()
    }
}

/// The lines of an ignore file; a missing or unreadable file has none.
pub fn read_lines(path: &Path) -> Vec<String> {
    match std::fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect(),
        Err(_) => Vec::new(),
    }
}

fn matcher<S: AsRef<str>>(dir: &Path, lines: impl IntoIterator<Item = S>) -> Gitignore {
    let mut builder = GitignoreBuilder::new(dir);
    for line in lines {
        // A line that is not a valid pattern is skipped, as git does.
        let _ = builder.add_line(None, line.as_ref());
    }
    builder.build().unwrap_or_else(|_| Gitignore::empty())
}

struct Walk<'a> {
    root: &'a Path,
    /// The global ignore file.
    global: Gitignore,
    /// The built-in rules, or None when switched off for this item.
    defaults: Option<Gitignore>,
    /// Rules from ignore files met on the way down, outermost first.
    nested: Vec<Gitignore>,
    out: Scan,
    /// When set, ignored folders met on the way are noted here (relative path).
    ignored_dirs: Option<Vec<String>>,
}

impl Walk<'_> {
    fn ignored(&self, path: &Path, is_dir: bool) -> bool {
        // Nearest ignore file first; the first one with an opinion decides.
        for rules in self.nested.iter().rev() {
            match rules.matched(path, is_dir) {
                Match::Ignore(_) => return true,
                Match::Whitelist(_) => return false,
                Match::None => {}
            }
        }
        match self.global.matched(path, is_dir) {
            Match::Ignore(_) => return true,
            Match::Whitelist(_) => return false,
            Match::None => {}
        }
        match &self.defaults {
            None => false,
            Some(rules) => rules.matched(path, is_dir).is_ignore() || (is_dir && is_build_target(path)),
        }
    }

    /// Take up the ignore file of a folder being entered, if it has one.
    fn enter(&mut self, dir: &Path) -> bool {
        let mut lines = read_lines(&dir.join(OLD_IGNORE_FILE));
        lines.extend(read_lines(&dir.join(IGNORE_FILE)));
        if !lines.is_empty() {
            self.nested.push(matcher(dir, &lines));
        }
        !lines.is_empty()
    }

    fn dir(&mut self, rel_dir: &str) {
        let dir = if rel_dir.is_empty() { self.root.to_path_buf() } else { self.root.join(rel_dir) };
        let pushed = self.enter(&dir);
        match std::fs::read_dir(&dir) {
            Err(_) => self.out.unreadable += 1,
            Ok(entries) => {
                let mut entries: Vec<_> = entries.filter_map(|e| e.ok()).collect();
                entries.sort_by_key(|e| e.file_name());
                for entry in entries {
                    self.entry(rel_dir, &entry);
                }
            }
        }
        if pushed {
            self.nested.pop();
        }
    }

    fn entry(&mut self, rel_dir: &str, entry: &std::fs::DirEntry) {
        let Ok(kind) = entry.file_type() else {
            self.out.unreadable += 1;
            return;
        };
        if kind.is_symlink() {
            self.out.skipped_links += 1;
            return;
        }
        // A name that is not valid text cannot be handed on reliably.
        let Some(name) = entry.file_name().to_str().map(str::to_string) else {
            self.out.unreadable += 1;
            return;
        };
        let rel = if rel_dir.is_empty() { name } else { format!("{rel_dir}/{name}") };
        if self.ignored(&entry.path(), kind.is_dir()) {
            self.out.ignored += 1;
            if kind.is_dir() {
                if let Some(found) = &mut self.ignored_dirs {
                    found.push(rel);
                }
            }
        } else if kind.is_dir() {
            self.dir(&rel);
        } else if kind.is_file() {
            match entry.metadata() {
                Ok(meta) => {
                    self.out.files.insert(rel, stamp(&meta));
                }
                Err(_) => self.out.unreadable += 1,
            }
        }
    }
}

impl<'a> Walk<'a> {
    fn new(root: &'a Path, global_lines: &[String], use_defaults: bool) -> Walk<'a> {
        Walk {
            root,
            global: matcher(root, global_lines),
            defaults: use_defaults.then(|| matcher(root, DEFAULTS)),
            nested: Vec::new(),
            out: Scan::default(),
            ignored_dirs: None,
        }
    }
}

fn stamp(meta: &std::fs::Metadata) -> (u64, i64) {
    (meta.len(), meta.mtime() * 1_000_000_000 + meta.mtime_nsec())
}

/// List the files under `root` that should be backed up. `root` may also be
/// a single file, in which case it is the only entry.
pub fn scan(root: &Path, global_lines: &[String], use_defaults: bool) -> Scan {
    if root.is_file() {
        let mut out = Scan::default();
        match (root.metadata(), root.file_name().and_then(|n| n.to_str())) {
            (Ok(meta), Some(name)) => {
                out.files.insert(name.to_string(), stamp(&meta));
            }
            _ => out.unreadable += 1,
        }
        return out;
    }
    let mut walk = Walk::new(root, global_lines, use_defaults);
    walk.dir("");
    walk.out
}

/// One file or folder inside an item, for showing its contents.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    /// Where it is on this Mac.
    pub path: String,
    pub folder: bool,
    pub size: u64,
    /// Seconds since 1970.
    pub modified: f64,
}

#[derive(Debug, Default, Serialize)]
pub struct Listing {
    /// Folders first, then files, each in name order.
    pub entries: Vec<Entry>,
    /// How many things at this level the ignore rules leave out.
    pub ignored: u64,
}

fn entry(name: &str, path: &Path, meta: &std::fs::Metadata) -> Option<Entry> {
    let (size, modified) = stamp(meta);
    Some(Entry {
        name: name.to_string(),
        path: path.to_str()?.to_string(),
        folder: meta.is_dir(),
        size: if meta.is_dir() { 0 } else { size },
        modified: modified as f64 / 1e9,
    })
}

/// What is backed up directly inside `sub`, a folder below `root` ("" for
/// `root` itself). The same rules as `scan`, one level at a time. `sub` must
/// stay inside `root` and must not be an ignored folder.
pub fn list(root: &Path, sub: &str, global_lines: &[String], use_defaults: bool) -> Result<Listing> {
    let mut listing = Listing::default();
    if root.is_file() {
        if !sub.trim_matches('/').is_empty() {
            bail!("'{sub}' is not inside this item.");
        }
        let name = root.file_name().and_then(|n| n.to_str()).unwrap_or("");
        listing.entries.extend(root.metadata().ok().and_then(|meta| entry(name, root, &meta)));
        return Ok(listing);
    }
    let mut walk = Walk::new(root, global_lines, use_defaults);
    let mut dir = root.to_path_buf();
    walk.enter(&dir);
    if sub.starts_with('/') {
        bail!("'{sub}' is not inside this item.");
    }
    for part in sub.split('/').filter(|part| !part.is_empty()) {
        if part == ".." || part == "." {
            bail!("'{sub}' is not inside this item.");
        }
        dir.push(part);
        let is_folder = dir.symlink_metadata().is_ok_and(|meta| meta.is_dir());
        if !is_folder || walk.ignored(&dir, true) {
            bail!("'{sub}' is not a backed-up folder of this item.");
        }
        walk.enter(&dir);
    }
    let Ok(found) = std::fs::read_dir(&dir) else {
        bail!("{} cannot be read.", dir.display());
    };
    for found in found.flatten() {
        let (Ok(kind), Some(name)) = (found.file_type(), found.file_name().to_str().map(str::to_string)) else { continue };
        if kind.is_symlink() || !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        if walk.ignored(&found.path(), kind.is_dir()) {
            listing.ignored += 1;
        } else if let Some(entry) = found.metadata().ok().and_then(|meta| entry(&name, &found.path(), &meta)) {
            listing.entries.push(entry);
        }
    }
    listing.entries.sort_by(|a, b| {
        (!a.folder, a.name.to_lowercase(), &a.name).cmp(&(!b.folder, b.name.to_lowercase(), &b.name))
    });
    Ok(listing)
}

// --- what would be backed up, before it is -------------------------------------

/// A folder the ignore rules leave out, with what is in it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct IgnoredFolder {
    /// Relative to the item's top folder.
    pub path: String,
    /// Bytes and files inside it; None when sizing was skipped (`fast`).
    pub bytes: Option<u64>,
    pub files: Option<u64>,
}

/// A folder directly inside the item, with what is backed up from it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TopFolder {
    pub name: String,
    pub files: u64,
    pub bytes: u64,
}

/// What a sync would take from a folder, and what the rules leave out.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Survey {
    pub total_files: u64,
    pub total_bytes: u64,
    /// Files and folders the rules leave out (a folder counts once).
    pub ignored: u64,
    /// The largest ignored folders, largest first (up to 10). In name order
    /// when sizing was skipped.
    pub largest_ignored: Vec<IgnoredFolder>,
    /// The folders directly inside the item with the most backed-up files (up to 10).
    pub busiest_folders: Vec<TopFolder>,
    pub skipped_links: u64,
    pub unreadable: u64,
}

/// Bytes and files below `dir`, without following links or applying rules.
fn du(dir: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0, 0);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            if kind.is_dir() {
                stack.push(entry.path());
            } else if kind.is_file() {
                files += 1;
                bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            }
        }
    }
    (bytes, files)
}

/// Look at what a sync of `root` would take, without registering or sending
/// anything. Ignored folders are not entered, except to size them; `fast`
/// skips the sizing.
pub fn survey(root: &Path, global_lines: &[String], use_defaults: bool, fast: bool) -> Survey {
    const SHOWN: usize = 10;
    let (scan, ignored_dirs) = if root.is_file() {
        (scan(root, global_lines, use_defaults), Vec::new())
    } else {
        let mut walk = Walk::new(root, global_lines, use_defaults);
        walk.ignored_dirs = Some(Vec::new());
        walk.dir("");
        (walk.out, walk.ignored_dirs.unwrap_or_default())
    };
    let mut largest: Vec<IgnoredFolder> = ignored_dirs
        .into_iter()
        .map(|path| {
            let (bytes, files) = if fast { (None, None) } else {
                let (bytes, files) = du(&root.join(&path));
                (Some(bytes), Some(files))
            };
            IgnoredFolder { path, bytes, files }
        })
        .collect();
    largest.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.path.cmp(&b.path)));
    largest.truncate(SHOWN);

    let mut tops: BTreeMap<&str, TopFolder> = BTreeMap::new();
    for (rel, (size, _)) in &scan.files {
        let Some((top, _)) = rel.split_once('/') else { continue };
        let entry = tops.entry(top).or_insert_with(|| TopFolder { name: top.to_string(), files: 0, bytes: 0 });
        entry.files += 1;
        entry.bytes += size;
    }
    let mut busiest: Vec<TopFolder> = tops.into_values().collect();
    busiest.sort_by(|a, b| b.files.cmp(&a.files).then_with(|| a.name.cmp(&b.name)));
    busiest.truncate(SHOWN);

    Survey {
        total_files: scan.files.len() as u64,
        total_bytes: scan.total_bytes(),
        ignored: scan.ignored,
        largest_ignored: largest,
        busiest_folders: busiest,
        skipped_links: scan.skipped_links,
        unreadable: scan.unreadable,
    }
}
