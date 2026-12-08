//! What carries over from before the rename of gi-backup to Offsite: the
//! data folder, keychain entries, ignore files and stores on drives. Only
//! temporary folders and an in-memory keychain are used.
mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;

use common::{tree, Tmp};
use offsite_core::{drives, ignore, secrets, Home};

#[test]
fn old_data_folder_is_moved_once_and_settings_follow() {
    let t = Tmp::new();
    let base = t.path.join("Application Support");
    let old = base.join("gi-backup");
    let root = old.join("backups").to_string_lossy().into_owned();
    tree(&old, &[("folders.json", "{}"), ("manifests/Docs.json", "{}")]);
    fs::write(old.join("config.toml"), format!("remote = \"gdrive:macOS\"\nbackup_root = \"{root}\"\n")).unwrap();

    let home = Home::in_base(&base);
    assert_eq!(home.dir(), base.join("offsite"));
    assert!(!old.exists(), "moved, not copied");
    assert!(home.dir().join("manifests/Docs.json").is_file());
    let settings: toml::Table = fs::read_to_string(home.config_path()).unwrap().parse().unwrap();
    assert_eq!(settings["remote"].as_str(), Some("gdrive:macOS"));
    assert_eq!(settings["backup_root"].as_str(), Some(home.dir().join("backups").to_str().unwrap()));

    // Later runs leave a folder that reappears under the old name alone.
    tree(&old, &[("stray", "")]);
    assert_eq!(Home::in_base(&base).dir(), base.join("offsite"));
    assert!(old.join("stray").exists());
}

#[test]
fn backup_root_elsewhere_is_left_as_it_is() {
    let t = Tmp::new();
    let base = t.path.join("Application Support");
    tree(&base.join("gi-backup"), &[("config.toml", "backup_root = \"/Volumes/Big/iphone\"\n")]);
    let home = Home::in_base(&base);
    assert_eq!(fs::read_to_string(home.config_path()).unwrap(), "backup_root = \"/Volumes/Big/iphone\"\n");
}

#[test]
fn nothing_moves_when_the_new_folder_exists_or_there_is_no_old_one() {
    let t = Tmp::new();
    let base = t.path.join("Application Support");
    tree(&base.join("offsite"), &[("config.toml", "new")]);
    tree(&base.join("gi-backup"), &[("config.toml", "old")]);
    let home = Home::in_base(&base);
    assert_eq!(fs::read_to_string(home.config_path()).unwrap(), "new");
    assert!(base.join("gi-backup/config.toml").exists());

    let empty = t.path.join("elsewhere");
    assert_eq!(Home::in_base(&empty).dir(), empty.join("offsite"));
    assert!(!empty.exists(), "nothing is created just by asking");
}

/// An in-memory keychain: (service, key) -> password.
#[derive(Default)]
struct Chain(RefCell<BTreeMap<(String, String), String>>);

impl Chain {
    fn read(&self, service: &str, key: &str) -> offsite_core::Result<Option<String>> {
        Ok(self.0.borrow().get(&(service.into(), key.into())).cloned())
    }
    fn write(&self, service: &str, key: &str, password: &str) -> offsite_core::Result<()> {
        self.0.borrow_mut().insert((service.into(), key.into()), password.into());
        Ok(())
    }
    fn get(&self, key: &str) -> Option<String> {
        secrets::carried_over(key, |s, k| self.read(s, k), |s, k, p| self.write(s, k, p)).unwrap()
    }
}

#[test]
fn keychain_entry_under_the_old_name_is_carried_over() {
    let chain = Chain::default();
    chain.write("gi-backup", "drive:Personal", "old pw").unwrap();
    assert_eq!(chain.get("drive:Personal").as_deref(), Some("old pw"));
    assert_eq!(chain.read("offsite", "drive:Personal").unwrap().as_deref(), Some("old pw"), "saved under the new name");
    assert_eq!(chain.read("gi-backup", "drive:Personal").unwrap().as_deref(), Some("old pw"), "the old entry stays");

    // The new name wins once it has an entry; a missing one stays missing.
    chain.write("offsite", "drive:Personal", "new pw").unwrap();
    assert_eq!(chain.get("drive:Personal").as_deref(), Some("new pw"));
    assert_eq!(chain.get("drive:Other"), None);
}

#[test]
fn keychain_value_still_answers_when_saving_under_the_new_name_fails() {
    let chain = Chain::default();
    chain.write("gi-backup", "folder:Private", "pw").unwrap();
    let got = secrets::carried_over(
        "folder:Private",
        |s, k| chain.read(s, k),
        |_, _, _| Err(offsite_core::Error::msg("keychain is locked")),
    );
    assert_eq!(got.unwrap().as_deref(), Some("pw"));
}

#[test]
fn ignore_file_from_before_the_rename_still_counts() {
    let t = Tmp::new();
    let root = tree(&t.path.join("Docs"), &[(".gibackupignore", "*.log\n*.dat\n"), (".offsiteignore", "!keep.dat\n"), ("a.log", ""), ("b.dat", ""), ("keep.dat", ""), ("c.txt", "")]);
    let names: Vec<String> = ignore::scan(&root, &[], true).files.into_keys().collect();
    assert_eq!(names, [".gibackupignore", ".offsiteignore", "c.txt", "keep.dat"]);
}

#[test]
fn store_folder_on_a_drive_keeps_an_old_store_in_place() {
    let t = Tmp::new();
    let volume = t.path.join("Volumes/Personal");
    fs::create_dir_all(&volume).unwrap();
    assert_eq!(drives::store_folder(&volume), volume.join("offsite"), "a new drive");

    tree(&volume.join("gi-backup"), &[("config", "")]);
    assert_eq!(drives::store_folder(&volume), volume.join("gi-backup"), "an old store is used where it is");

    tree(&volume.join("offsite"), &[("config", "")]);
    assert_eq!(drives::store_folder(&volume), volume.join("offsite"), "a store under the new name comes first");

    let other = tree(&t.path.join("Volumes/Other/gi-backup"), &[("notes.txt", "")]);
    assert_eq!(drives::store_folder(other.parent().unwrap()), t.path.join("Volumes/Other/offsite"), "a folder without a store is not one");
}
