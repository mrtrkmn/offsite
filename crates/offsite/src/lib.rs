//! Command line for Offsite. Every command that reports something takes
//! `--json`; that output is the menu bar app's interface.

#[cfg(feature = "phone")]
use std::path::Path;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use offsite_core::config::{self, Config};
use offsite_core::mirror::Mirror;
#[cfg(feature = "rclone")]
use offsite_core::mirror::{Browser, Client, Rclone};
#[cfg(feature = "phone")]
use offsite_core::phone::{self, Phone, PhoneState, Pmd};
use offsite_core::runner::Runner;
use offsite_core::secrets::Secrets;
use offsite_core::store::Store;
use offsite_core::sync::{Engine, SyncResult, Target};
#[cfg(feature = "launchd")]
use offsite_core::schedule;
#[cfg(feature = "phone")]
use offsite_core::{backupdir, upload, whatsapp};
use offsite_core::{bail, drives, items, lock, progress, Home, Result};
use serde::Serialize;
use serde_json::json;

#[cfg(feature = "phone")]
mod phone_cmds;

/// Where the tool prints and asks. Tests replace it.
pub trait Console {
    fn out(&mut self, text: &str);
    fn err(&mut self, text: &str);
    /// One line from standard input, for passwords handed over by the app.
    fn read_line(&mut self) -> String;
    /// Ask on the terminal without showing what is typed.
    fn ask_secret(&mut self, prompt: &str) -> Result<String>;
}

/// The outside world a command works with.
pub struct Ctx<'a> {
    pub home: Home,
    pub runner: &'a dyn Runner,
    pub secrets: &'a dyn Secrets,
    pub store: &'a dyn Store,
    /// The way to the iPhone. None picks the one named in the settings.
    #[cfg(feature = "phone")]
    pub phone: Option<&'a dyn Phone>,
    /// Where launchd agents are installed.
    #[cfg(feature = "launchd")]
    pub agents_dir: PathBuf,
    /// This program's own location, for the schedule to start it.
    pub exe: PathBuf,
    pub console: &'a mut dyn Console,
}

#[derive(Parser)]
#[command(name = "offsite", version, about = "Keep an iPhone backup and chosen Mac folders on Google Drive and external drives.")]
struct Cli {
    /// Settings file to use instead of the default one
    #[arg(long, global = true)]
    config: Option<PathBuf>,
    /// Print the result as JSON
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[cfg(feature = "phone")]
    /// Set up the iPhone backup: choose the phone and its backup password
    Init {
        /// rclone destination, for example gdrive:macOS (normally set by 'login')
        #[arg(long)]
        remote: Option<String>,
        #[arg(long, value_parser = ["full", "whatsapp"])]
        scope: Option<String>,
        /// Read the backup password from standard input instead of asking
        #[arg(long)]
        password_stdin: bool,
    },
    #[cfg(feature = "phone")]
    /// Check that everything is ready
    Doctor,
    #[cfg(feature = "phone")]
    /// Back up the iPhone, then send the backup to the destinations
    Run {
        /// Exit quietly when no iPhone is connected (used by the schedule)
        #[arg(long)]
        skip_if_no_device: bool,
    },
    #[cfg(feature = "phone")]
    /// Back up the iPhone to this Mac only
    Backup,
    #[cfg(feature = "phone")]
    /// Upload the iPhone backup already on this Mac
    Upload,
    #[cfg(feature = "phone")]
    /// Build the readable WhatsApp archive (optional, needs Python)
    ExportWhatsapp {
        #[arg(long)]
        upload: bool,
    },
    #[cfg(feature = "phone")]
    /// Download the iPhone backup from Google Drive
    RestoreFetch {
        dest: PathBuf,
        #[arg(long)]
        udid: Option<String>,
        /// Accept a copy that is not marked complete
        #[arg(long)]
        force: bool,
    },
    /// Sign in to Google Drive
    Login(LoginArgs),
    /// Choose folders and files to sync
    #[command(subcommand)]
    Folder(FolderCommand),
    /// Sync folders now
    Sync(SyncArgs),
    /// Show account, space and last syncs, and the progress of a running sync
    Status,
    /// The progress of the sync running now (only reads a file; for the app to poll)
    Progress,
    /// Show where the ignore file for all items is, creating it if needed
    Ignore,
    /// What the schedule runs: sync everything that can be reached. Items
    /// added less than 10 minutes ago wait for 'offsite sync' first.
    Auto {
        /// A volume was just mounted: back up to plugged-in drives only, and
        /// only if a known drive has been connected since the last run
        #[arg(long)]
        mounted: bool,
    },
    #[cfg(feature = "launchd")]
    /// Run automatically: every hour, and when a drive is plugged in
    Schedule {
        #[arg(value_enum)]
        action: ScheduleAction,
    },
    /// Set up external drives as a second destination
    #[command(subcommand)]
    Drive(DriveCommand),
    /// Backups on Google Drive and on plugged-in drives, also those not set up on this Mac
    Discover,
    /// List the earlier versions kept on external drives
    Snapshots {
        /// Only this item
        item: Option<String>,
        /// Only this drive
        #[arg(long)]
        drive: Option<String>,
    },
    /// Get an item back from an external drive
    Restore {
        item: String,
        dest: PathBuf,
        /// The drive to read from; not needed when only one is plugged in
        #[arg(long)]
        from: Option<String>,
        /// An earlier version, by the id that 'snapshots' shows; the latest when left out
        #[arg(long)]
        at: Option<String>,
    },
}

#[derive(Subcommand)]
enum DriveCommand {
    /// Start backing up to a plugged-in drive, e.g. /Volumes/NAME
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Read the store's password from standard input instead of asking
        #[arg(long)]
        password_stdin: bool,
    },
    List,
    /// Stop using a drive; what is on it is left in place
    Remove { name: String },
    /// Verify the drive's backup store now
    Check {
        name: String,
        /// Also read back every stored byte (slow, thorough)
        #[arg(long)]
        read_data: bool,
    },
}

#[cfg(feature = "launchd")]
#[derive(Clone, Copy, clap::ValueEnum)]
enum ScheduleAction {
    Install,
    Remove,
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum To {
    /// External drives only
    Drive,
    /// Google Drive only
    Gdrive,
}

/// The Drive folder everything goes into unless the person picks another.
/// The App Store build keeps its own, so the two builds never share a folder.
#[cfg(not(feature = "appstore"))]
const DEFAULT_DRIVE_FOLDER: &str = "macOS";
#[cfg(feature = "appstore")]
const DEFAULT_DRIVE_FOLDER: &str = "Offsite";

/// The App Store build signs in inside the app; the app hands the refresh
/// token over on standard input once, and it is kept in the keychain.
#[cfg(not(feature = "rclone"))]
#[derive(Args)]
struct LoginArgs {
    /// Drive folder to keep everything in
    #[arg(long, default_value = DEFAULT_DRIVE_FOLDER)]
    folder: String,
    /// The OAuth client the app signed in with
    #[arg(long)]
    client_id: Option<String>,
    /// Read the refresh token from standard input
    #[arg(long)]
    token_stdin: bool,
}

#[cfg(feature = "rclone")]
#[derive(Args)]
struct LoginArgs {
    /// Drive folder to keep everything in
    #[arg(long, default_value = DEFAULT_DRIVE_FOLDER)]
    folder: String,
    #[arg(long, default_value = "gdrive")]
    remote_name: String,
    /// Your own Google client ID (optional, faster). Also switches an
    /// existing sign-in over to it. Its secret is asked for without showing it
    #[arg(long)]
    client_id: Option<String>,
    /// Read the client secret from standard input
    #[arg(long, requires = "client_id", conflicts_with = "client_secret")]
    client_secret_stdin: bool,
    /// The client secret on the command line, where other programs can see
    /// it; prefer the prompt or --client-secret-stdin
    #[arg(long, requires = "client_id")]
    client_secret: Option<String>,
    /// Open the sign-in page in this app, e.g. Safari or "Google Chrome"
    #[arg(long, value_name = "APP", conflicts_with = "no_browser")]
    browser: Option<String>,
    /// Open no browser; print the sign-in link to open by hand
    #[arg(long)]
    no_browser: bool,
}

#[derive(Subcommand)]
enum FolderCommand {
    /// Start syncing a folder or a single file
    Add {
        path: PathBuf,
        #[arg(long)]
        name: Option<String>,
        /// Protect with a password
        #[arg(long)]
        lock: bool,
        /// Read the password from standard input instead of asking
        #[arg(long)]
        password_stdin: bool,
        /// Do not apply the built-in ignore rules (.DS_Store, node_modules/, ...) to this item
        #[arg(long)]
        no_default_ignores: bool,
        /// Only show what would be backed up; nothing is registered
        #[arg(long)]
        dry_run: bool,
        /// With --dry-run: do not size the ignored folders
        #[arg(long, requires = "dry_run")]
        fast: bool,
    },
    /// Show what an item backs up and what its ignore rules leave out
    Preview {
        name: String,
        /// Do not size the ignored folders
        #[arg(long)]
        fast: bool,
    },
    List,
    /// Show what is backed up inside an item, one folder level at a time
    Files {
        name: String,
        /// A folder inside the item; its top level when left out
        sub: Option<String>,
    },
    /// Stop syncing; the copies already made are left in place
    Remove { name: String },
    Pause { name: String },
    Resume { name: String },
    /// Back an item up from the place its folder was moved to; its history,
    /// settings and password stay
    Move { name: String, path: PathBuf },
    /// Download an item's copy from Drive
    Restore {
        name: String,
        dest: PathBuf,
        /// For a locked backup that is not set up on this Mac: read its password from standard input
        #[arg(long)]
        password_stdin: bool,
    },
}

#[derive(Args)]
struct SyncArgs {
    /// Only this item
    name: Option<String>,
    /// Only show what would happen
    #[arg(long)]
    dry_run: bool,
    /// Accept that a folder which had files is now empty
    #[arg(long)]
    allow_empty: bool,
    /// Limit the run to one kind of destination
    #[arg(long, value_enum)]
    to: Option<To>,
}

/// Run one command line. Returns the exit code.
pub fn run(args: Vec<String>, ctx: &mut Ctx) -> i32 {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(err) => {
            // Help and version are "errors" to the parser but not to the person.
            let text = err.render().to_string();
            if err.use_stderr() {
                ctx.console.err(&text);
                return 2;
            }
            ctx.console.out(&text);
            return 0;
        }
    };
    let config_path = cli.config.clone().unwrap_or_else(|| ctx.home.config_path());
    let mut app = App { ctx, json: cli.json, config_path, progress: None };
    match app.dispatch(cli.command) {
        Ok(code) => code,
        Err(err) => {
            app.ctx.console.err(&format!("offsite: error: {err}\n"));
            1
        }
    }
}

struct App<'a, 'b> {
    ctx: &'a mut Ctx<'b>,
    json: bool,
    config_path: PathBuf,
    /// Live progress of the sync this command is running, if any.
    progress: Option<std::sync::Arc<progress::Reporter>>,
}

/// A size for people: 999 B, 1.5 KB, 2.0 GB.
pub fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if value < 1000.0 {
            return if unit == "B" { format!("{value:.0} B") } else { format!("{value:.1} {unit}") };
        }
        value /= 1000.0;
    }
    format!("{value:.1} TB")
}

impl App<'_, '_> {
    fn dispatch(&mut self, command: Command) -> Result<i32> {
        match command {
            #[cfg(feature = "phone")]
            Command::Init { remote, scope, password_stdin } => self.init(remote, scope, password_stdin),
            #[cfg(feature = "phone")]
            Command::Doctor => self.doctor(),
            #[cfg(feature = "phone")]
            Command::Run { skip_if_no_device } => self.run_phone(skip_if_no_device),
            #[cfg(feature = "phone")]
            Command::Backup => self.backup_only(),
            #[cfg(feature = "phone")]
            Command::Upload => self.upload_only(),
            #[cfg(feature = "phone")]
            Command::ExportWhatsapp { upload } => self.export_whatsapp(upload),
            #[cfg(feature = "phone")]
            Command::RestoreFetch { dest, udid, force } => self.restore_fetch(dest, udid, force),
            Command::Login(args) => self.login(args),
            Command::Folder(command) => self.folder(command),
            Command::Sync(args) => self.sync(args),
            Command::Status => self.status(),
            Command::Progress => self.progress_now(),
            Command::Ignore => self.ignore(),
            Command::Auto { mounted } => self.auto(mounted),
            #[cfg(feature = "launchd")]
            Command::Schedule { action } => self.schedule(action),
            Command::Drive(command) => self.drive(command),
            Command::Discover => self.discover(),
            Command::Snapshots { item, drive } => self.snapshots(item, drive),
            Command::Restore { item, dest, from, at } => self.restore(item, dest, from, at),
        }
    }

    // --- small helpers ------------------------------------------------------

    /// Progress for a person. With --json it goes to standard error so that
    /// standard output stays one JSON document.
    fn say(&mut self, message: &str) {
        let line = format!("offsite: {message}\n");
        if self.json {
            self.ctx.console.err(&line);
        } else {
            self.ctx.console.out(&line);
        }
    }

    fn emit(&mut self, payload: impl Serialize, text: String) {
        if self.json {
            let text = serde_json::to_string_pretty(&payload).expect("plain data");
            self.ctx.console.out(&format!("{text}\n"));
        } else {
            self.ctx.console.out(&format!("{text}\n"));
        }
    }

    fn config(&self) -> Result<Config> {
        config::load(&self.config_path, &self.ctx.home)
    }

    #[cfg(feature = "rclone")]
    fn rclone(&self, config: &Config) -> Rclone<'_> {
        Rclone::new(self.ctx.runner, config.transfers)
    }

    /// The way to Google Drive: rclone in the Developer ID build, the Drive
    /// API in the App Store build.
    fn mirror(&self, config: &Config) -> Box<dyn Mirror + '_> {
        #[cfg(feature = "rclone")]
        return Box::new(self.rclone(config));
        #[cfg(not(feature = "rclone"))]
        {
            let token = self.ctx.secrets.get(GOOGLE_TOKEN).unwrap_or_default();
            Box::new(offsite_core::gdrive::mirror::GoogleDrive::new(google_api(&config.google_client_id, &token)))
        }
    }

    /// Whether the tool that reaches Google Drive is there at all.
    fn mirror_present(&self) -> bool {
        !cfg!(feature = "rclone") || self.ctx.runner.has_program("rclone")
    }

    fn engine<'c>(&'c self, config: &'c Config) -> Engine<'c> {
        Engine {
            home: &self.ctx.home,
            config,
            mirror: self.mirror(config),
            store: self.ctx.store,
            secrets: self.ctx.secrets,
            progress: self.progress.clone(),
        }
    }

    #[cfg(feature = "rclone")]
    fn need_rclone(&self) -> Result<()> {
        if !self.ctx.runner.has_program("rclone") {
            bail!("rclone is not installed. Install it with: brew install rclone");
        }
        Ok(())
    }

    fn new_password(&mut self, from_stdin: bool, what: &str) -> Result<String> {
        let password = if from_stdin {
            self.ctx.console.read_line().trim_end_matches(['\n', '\r']).to_string()
        } else {
            self.say(&format!("if this password is lost, {what} cannot be recovered"));
            let first = self.ctx.console.ask_secret("Password: ")?;
            if first != self.ctx.console.ask_secret("Repeat the password: ")? {
                bail!("The passwords do not match.");
            }
            first
        };
        if password.is_empty() {
            bail!("The password cannot be empty.");
        }
        Ok(password)
    }

    // --- commands -----------------------------------------------------------

    #[cfg(feature = "rclone")]
    fn login(&mut self, args: LoginArgs) -> Result<i32> {
        self.need_rclone()?;
        let mut config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        let name = args.remote_name.as_str();
        let secret = match &args.client_id {
            None => None,
            Some(_) => Some(self.client_secret(&args)?),
        };
        let client = args.client_id.as_deref().zip(secret.as_deref()).map(|(id, secret)| Client { id, secret });
        let browser = match (&args.browser, args.no_browser) {
            (_, true) => Browser::Off,
            (Some(app), false) => Browser::App(app.clone()),
            (None, false) => Browser::Default,
        };
        let opens = match &browser {
            Browser::Default => "your browser will open".to_string(),
            Browser::App(app) => format!("{app} will open"),
            Browser::Off => "open the link that rclone prints below (http://127.0.0.1:53682/auth?...) in a browser on this Mac".to_string(),
        };
        let kind = self.rclone(&config).remote_type(&format!("{name}:"))?;
        let created = kind.is_none();
        match kind.as_deref() {
            None => {
                self.say(&format!("{opens} for Google sign-in"));
                if let Err(err) = self.rclone(&config).create_remote(name, client, &browser) {
                    // Made by this run and not finished: leave nothing half-done behind.
                    self.rclone(&config).delete_remote(name);
                    bail!("{err} The unfinished rclone remote '{name}' was removed; run 'offsite login' again.");
                }
            }
            Some("drive") => {
                if let Some(client) = client {
                    self.say(&format!("switching '{name}' to the client ID {}; {opens} to sign in again", client.id));
                    self.rclone(&config).update_client(name, client, &browser)?;
                } else if self.rclone(&config).has_token(name)? && self.rclone(&config).space(&format!("{name}:")).is_some() {
                    self.say("already signed in");
                } else {
                    self.say(&format!("the sign-in is missing or no longer works; {opens} to renew it"));
                    self.rclone(&config).reconnect(name, &browser)?;
                }
            }
            Some(_) => bail!("rclone remote '{name}' exists but is not Google Drive."),
        }
        if let Some(client) = client {
            if let Err(err) = self.rclone(&config).save_client_secret(name, client.secret) {
                if created {
                    self.rclone(&config).delete_remote(name);
                }
                return Err(err);
            }
        }
        config.remote = format!("{name}:{}", args.folder);
        config.validate()?;
        config::save(&config, &self.config_path)?;
        self.emit(json!({"remote": config.remote}), format!("offsite: signed in; files will go to the Drive folder '{}'", args.folder));
        Ok(0)
    }

    /// The secret that goes with --client-id: from the command line, standard
    /// input, or asked for without showing it.
    #[cfg(feature = "rclone")]
    fn client_secret(&mut self, args: &LoginArgs) -> Result<String> {
        let secret = if let Some(secret) = &args.client_secret {
            secret.clone()
        } else if args.client_secret_stdin {
            self.ctx.console.read_line().trim().to_string()
        } else {
            self.ctx.console.ask_secret("Client secret (not shown): ")?.trim().to_string()
        };
        if secret.is_empty() {
            bail!("A client secret is needed with --client-id.");
        }
        Ok(secret)
    }

    fn folder(&mut self, command: FolderCommand) -> Result<i32> {
        let home = self.ctx.home.clone();
        match command {
            FolderCommand::Add { path, name, lock, password_stdin, no_default_ignores, dry_run, fast } => {
                let mut item = items::prepare(&home, &path, name.as_deref(), lock, !no_default_ignores)?;
                if dry_run {
                    let survey = items::survey(&home, &item, fast)?;
                    let text = format!("'{}' would back up {}\nnothing was added", item.name, describe_survey(&survey));
                    self.emit(json!({"item": item, "preview": survey}), text);
                    return Ok(0);
                }
                let password = if lock { Some(self.new_password(password_stdin, "the files in this item")?) } else { None };
                if let Some(password) = &password {
                    self.check_existing_lock(&item.name, password)?;
                }
                // Look first, register after: an interrupted look leaves nothing behind.
                let planned = items::plan(&home, &item)?;
                let (preview, local) = (planned.plan, planned.files);
                let until = chrono::Utc::now() + chrono::Duration::minutes(items::HOLD_MINUTES);
                item.hold_until = until.format("%Y-%m-%dT%H:%M:%S+00:00").to_string();
                items::register(&home, &item)?;
                if let Some(password) = &password {
                    if let Err(err) = self.ctx.secrets.store(&format!("folder:{}", item.name), password) {
                        items::remove(&home, &item.name)?;
                        return Err(err);
                    }
                }
                let adopted = self.adopt(&item, &local, password.as_deref());
                let text = format!(
                    "added '{}'{}: {} files, {}, {} ignored\n\
                     scheduled backups leave it alone until 'offsite sync' has run or until {} \
                     (10 minutes); see what it takes with 'offsite folder preview {}'",
                    item.name,
                    if item.locked { " (locked)" } else { "" },
                    preview.total_files,
                    size(preview.total_bytes),
                    preview.ignored,
                    until.with_timezone(&chrono::Local).format("%H:%M"),
                    shell_word(&item.name)
                );
                let text = if adopted > 0 { format!("{text}\n{adopted} files are already on Google Drive and are not uploaded again") } else { text };
                self.emit(json!({"item": item, "preview": preview, "adopted": adopted}), text);
            }
            FolderCommand::Preview { name, fast } => {
                let all = items::load(&home)?;
                let item = items::find(&all, &name)?;
                let survey = items::survey(&home, item, fast)?;
                let text = format!("'{}' backs up {}", item.name, describe_survey(&survey));
                self.emit(json!({"item": item, "preview": survey}), text);
            }
            FolderCommand::List => {
                let all = items::load(&home)?;
                let lines: Vec<String> = all
                    .iter()
                    .map(|i| {
                        format!(
                            "{:<24} {}{}{}  last sync: {}{}",
                            i.name,
                            if i.locked { "locked " } else { "" },
                            if i.paused { "paused " } else { "" },
                            i.path,
                            if i.last_sync.is_empty() { "never" } else { &i.last_sync },
                            if i.last_error.is_empty() { String::new() } else { format!("  ERROR: {}", i.last_error) }
                        )
                    })
                    .collect();
                let text = if lines.is_empty() { "nothing is being synced yet".to_string() } else { lines.join("\n") };
                self.emit(&all, text);
            }
            FolderCommand::Files { name, sub } => {
                let all = items::load(&home)?;
                let listing = items::files(&home, items::find(&all, &name)?, sub.as_deref().unwrap_or(""))?;
                let lines: Vec<String> = listing
                    .entries
                    .iter()
                    .map(|e| if e.folder { format!("{}/", e.name) } else { format!("{}  {}", e.name, size(e.size)) })
                    .collect();
                let text = format!("{}\n({} ignored here)", lines.join("\n"), listing.ignored);
                self.emit(&listing, text);
            }
            FolderCommand::Remove { name } => {
                let item = items::remove(&home, &name)?;
                let text = format!("stopped syncing '{}'. Its copy on Drive was left in place.", item.name);
                self.emit(&item, text);
            }
            FolderCommand::Move { name, path } => {
                let item = items::relocate(&home, &name, &path)?;
                let text = format!("'{}' is backed up from {} now", item.name, item.path);
                self.emit(json!({"item": item}), text);
            }
            FolderCommand::Pause { name } => {
                let item = items::set_paused(&home, &name, true)?;
                let text = format!("'{}' paused", item.name);
                self.emit(&item, text);
            }
            FolderCommand::Resume { name } => {
                let item = items::set_paused(&home, &name, false)?;
                let text = format!("'{}' resumed", item.name);
                self.emit(&item, text);
            }
            FolderCommand::Restore { name, dest, password_stdin } => {
                let config = self.config()?;
                let all = items::load(&home)?;
                match all.iter().find(|i| i.name == name) {
                    Some(item) => self.engine(&config).restore(item, &dest)?,
                    None => self.restore_found(&config, &name, &dest, password_stdin)?,
                }
                let text = format!("'{name}' downloaded to {}", dest.display());
                self.emit(json!({"name": name, "dest": dest}), text);
            }
        }
        Ok(0)
    }

    fn sync(&mut self, args: SyncArgs) -> Result<i32> {
        let (config, target) = self.plan_run(args.to)?;
        let home = self.ctx.home.clone();
        if args.dry_run {
            return self.sync_dry_run(&args, target);
        }
        let results = {
            let _lock = lock::single_run(&home.lock_path())?;
            self.progress = Some(std::sync::Arc::new(progress::Reporter::start(&home)));
            let results = self.engine(&config).sync_all(args.name.as_deref(), args.allow_empty, target);
            self.progress = None; // removes progress.json
            results?
        };
        let lines: Vec<String> = results.iter().map(describe).collect();
        let text = if lines.is_empty() { "nothing is being synced yet".to_string() } else { lines.join("\n") };
        let failed = results.iter().any(|r| r.failed());
        self.emit(&results, text);
        Ok(if failed { 1 } else { 0 })
    }

    /// What `sync` would do, per item, without changing anything: what goes
    /// to Google Drive and to history there, and which drives would get a version.
    fn sync_dry_run(&mut self, args: &SyncArgs, target: Target) -> Result<i32> {
        let home = self.ctx.home.clone();
        let all = items::load(&home)?;
        let chosen: Vec<&items::Item> = match &args.name {
            Some(name) => vec![items::find(&all, name)?],
            None => all.iter().filter(|i| !i.paused).collect(),
        };
        let known = if target == Target::Mirror { Vec::new() } else { drives::load(&home)? };
        let mut rows = Vec::new();
        let mut lines = Vec::new();
        for item in chosen {
            let plan = items::plan(&home, item)?.plan;
            let drive_rows: Vec<serde_json::Value> = known
                .iter()
                .map(|d| {
                    let connected = self.ctx.store.exists(&d.store_path());
                    json!({"drive": d.name, "state": if connected { "would store" } else { "not connected" }})
                })
                .collect();
            let mut parts = Vec::new();
            if target != Target::Drives {
                parts.push(format!(
                    "would upload {} files ({}), {}",
                    plan.upload.len(),
                    size(plan.upload_bytes),
                    history_words(plan.replaced, plan.remove.len() as u64, "would move")
                ));
            }
            for (d, row) in known.iter().zip(&drive_rows) {
                if row["state"] == "would store" {
                    parts.push(format!("{}: would store a version of {} files ({}; unchanged data is not stored again)", d.name, plan.total_files, size(plan.total_bytes)));
                } else {
                    parts.push(format!("{}: not connected", d.name));
                }
            }
            lines.push(format!("{}: {}; {} ignored", plan.name, parts.join("; "), plan.ignored));
            let mut row = serde_json::to_value(&plan).expect("plain data");
            row["drive_copy"] = json!(target != Target::Drives);
            row["drives"] = json!(drive_rows);
            rows.push(row);
        }
        lines.push("nothing was changed".into());
        self.emit(&rows, lines.join("\n"));
        Ok(0)
    }

    /// The settings and destinations for a run. Without a Google sign-in a
    /// run still goes to external drives, if any are set up.
    fn plan_run(&self, to: Option<To>) -> Result<(Config, Target)> {
        let config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        let target = match to {
            Some(To::Drive) => Target::Drives,
            Some(To::Gdrive) => Target::Mirror,
            None if !config.remote.contains(':') && !drives::load(&self.ctx.home)?.is_empty() => Target::Drives,
            None => Target::All,
        };
        if target != Target::Drives {
            // Reports a missing or wrong settings file in the usual words.
            return Ok((self.config()?, target));
        }
        Ok((config, target))
    }

    fn auto(&mut self, mounted: bool) -> Result<i32> {
        let home = self.ctx.home.clone();
        // Any volume being mounted (a disk image too) starts the mount agent;
        // it only acts when a known drive has been connected since the last run.
        let new = drives::newly_connected(&home, self.ctx.store)?;
        if mounted && new.is_empty() {
            // Still note drives that have gone, so plugging one in again counts.
            drives::note_connected(&home, self.ctx.store)?;
            return Ok(0);
        }
        let Ok(_lock) = lock::single_run(&home.lock_path()) else {
            self.say("another run is in progress; leaving it to finish");
            return Ok(0);
        };
        // Noted only by a run that goes ahead, so a drive met while another
        // run was busy still counts as new next time.
        drives::note_connected(&home, self.ctx.store)?;
        if mounted {
            self.say(&format!("drive connected: {}", new.join(", ")));
        }
        let (config, target) = self.plan_run(mounted.then_some(To::Drive))?;
        self.progress = Some(std::sync::Arc::new(progress::Reporter::start(&home)));
        let results = self.engine(&config).sync_scheduled(target);
        self.progress = None; // removes progress.json
        let results = results?;
        for result in &results {
            self.say(&describe(result));
        }
        #[allow(unused_mut)]
        let mut failed = results.iter().any(|r| r.failed());
        #[cfg(feature = "phone")]
        if let Err(err) = self.auto_phone(&config, target) {
            self.ctx.console.err(&format!("offsite: error: {err}\n"));
            failed = true;
        }
        Ok(if failed { 1 } else { 0 })
    }


    #[cfg(feature = "launchd")]
    fn schedule(&mut self, action: ScheduleAction) -> Result<i32> {
        let dir = self.ctx.agents_dir.clone();
        match action {
            ScheduleAction::Install => {
                let config_path = std::path::absolute(&self.config_path)?;
                schedule::install(self.ctx.runner, &dir, &self.ctx.exe, &config_path, &self.ctx.home)?;
                let text = format!(
                    "offsite: runs every hour and when a drive is plugged in; output goes to {}",
                    schedule::log_path().display()
                );
                self.emit(json!({"installed": true}), text);
            }
            ScheduleAction::Remove => {
                let removed = schedule::remove(self.ctx.runner, &dir)?;
                let text = if removed { "offsite: schedule removed" } else { "offsite: no schedule was installed" };
                self.emit(json!({"installed": false}), text.to_string());
            }
        }
        Ok(0)
    }

    fn progress_now(&mut self) -> Result<i32> {
        let live = progress::read(&self.ctx.home);
        let text = live.as_ref().map_or_else(|| "no sync is running".to_string(), progress_line);
        self.emit(&live, text);
        Ok(0)
    }

    fn ignore(&mut self) -> Result<i32> {
        let path = self.ctx.home.global_ignore_path();
        if !path.exists() {
            std::fs::create_dir_all(self.ctx.home.dir())?;
            std::fs::write(&path, offsite_core::ignore::template())?;
        }
        self.emit(json!({"path": path}), path.display().to_string());
        Ok(0)
    }

    fn status(&mut self) -> Result<i32> {
        // Also works before anything is set up, so the app can show its first screen.
        let config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        let home = self.ctx.home.clone();
        let drive = if config.remote.contains(':') && self.mirror_present() {
            self.mirror(&config).space(&config.remote_name())
        } else {
            None
        };
        let all = items::load(&home)?;
        let known = self.drive_rows()?;
        let (phone_json, phone_line) = self.phone_status(&config);
        let live = progress::read(&home);
        let mut text = vec![format!(
            "destination: {} ({})",
            if config.remote.is_empty() { "not chosen yet" } else { &config.remote },
            if drive.is_some() { "signed in" } else { "NOT signed in or not reachable" }
        )];
        if let Some(free) = drive.as_ref().and_then(|d| d.free) {
            let used = drive.as_ref().and_then(|d| d.used).unwrap_or(0);
            text.push(format!("Drive space: {} used, {} free", size(used), size(free)));
        }
        text.extend(phone_line);
        for i in &all {
            // The item in flight: its progress instead of the figures from its last sync.
            if let Some(live) = live.as_ref().filter(|p| p.item == i.name) {
                text.push(progress_line(live));
                continue;
            }
            text.push(format!(
                "{}: {} files, {}, last sync {}{}{}",
                i.name,
                i.files,
                size(i.bytes),
                if i.last_sync.is_empty() { "never" } else { &i.last_sync },
                if i.paused { " [paused]" } else { "" },
                if i.last_error.is_empty() { String::new() } else { format!(" ERROR: {}", i.last_error) }
            ));
        }
        for d in &known {
            text.push(format!(
                "drive {}: {}, last backup {}{}",
                d.drive.name,
                if d.connected { "connected".to_string() } else { format!("not connected, last seen {}", or_never(&d.drive.last_seen)) },
                or_never(&d.drive.last_backup),
                if d.drive.last_error.is_empty() { String::new() } else { format!(" PROBLEM: {}", d.drive.last_error) }
            ));
        }
        if let Some(live) = live.as_ref().filter(|p| !all.iter().any(|i| i.name == p.item)) {
            text.push(progress_line(live));
        }
        let payload = json!({
            "progress": live,
            "remote": config.remote,
            "signed_in": drive.is_some(),
            "sign_in_needed": drive.is_none() && config.remote.contains(':') && self.mirror(&config).sign_in_needed().is_some(),
            "drive": drive,
            "items": all,
            "drives": known,
            "schedule": {"installed": self.schedule_installed()},
            "phone": phone_json,
        });
        self.emit(payload, text.join("\n"));
        Ok(0)
    }
}

/// One line about a running sync, e.g. "Documents: uploading 31,204 of
/// 177,676 files, 2.4 GB of 11.8 GB, 1.2 MB/s, about 11 hours left".
pub fn progress_line(p: &progress::Progress) -> String {
    let mut parts = Vec::new();
    let doing = match p.phase.as_str() {
        "scanning" => "looking for changes".to_string(),
        "checking" => "checking what is already on Drive".to_string(),
        "uploading" => "uploading".to_string(),
        "storing_on_drive" => format!("storing a version on {}", p.drive.as_deref().unwrap_or("a drive")),
        "finishing" => "finishing".to_string(),
        other => other.to_string(),
    };
    if p.phase == "checking" {
        // Confirming files already in place: a count, no speed or time left.
        let place = if p.item_count > 1 { format!(" (item {} of {})", p.item_index, p.item_count) } else { String::new() };
        let counted = if p.files_total > 0 {
            format!(", {} of {} files checked", progress::count(p.files_done), progress::count(p.files_total))
        } else {
            String::new()
        };
        return format!("{}{place}: {doing}{counted}", p.item);
    }
    let mut first = doing;
    if p.files_total > 0 {
        first.push_str(&format!(" {} of {} files", progress::count(p.files_done), progress::count(p.files_total)));
    }
    parts.push(first);
    if p.bytes_total > 0 {
        parts.push(format!("{} of {}", size(p.bytes_done), size(p.bytes_total)));
    }
    if let Some(rate) = p.bytes_per_second.filter(|r| *r > 0.0) {
        parts.push(format!("{}/s", size(rate.round() as u64)));
    }
    match p.eta_seconds {
        Some(eta) => parts.push(format!("{} left", progress::duration(eta))),
        None if matches!(p.phase.as_str(), "uploading" | "storing_on_drive") => parts.push("estimating time left".into()),
        None => {}
    }
    let place = if p.item_count > 1 { format!(" (item {} of {})", p.item_index, p.item_count) } else { String::new() };
    format!("{}{place}: {}", p.item, parts.join(", "))
}

/// A name as typed in a shell.
fn shell_word(name: &str) -> String {
    if name.contains(' ') { format!("'{name}'") } else { name.to_string() }
}

/// What a preview found, for people.
fn describe_survey(s: &offsite_core::ignore::Survey) -> String {
    let mut lines = vec![format!("{} files, {}; {} ignored", s.total_files, size(s.total_bytes), s.ignored)];
    if !s.largest_ignored.is_empty() {
        lines.push("largest ignored folders:".into());
        for f in &s.largest_ignored {
            match (f.bytes, f.files) {
                (Some(bytes), Some(files)) => lines.push(format!("  {:>9}  {:>8} files  {}/", size(bytes), files, f.path)),
                _ => lines.push(format!("  {}/", f.path)),
            }
        }
    }
    if !s.busiest_folders.is_empty() {
        lines.push("folders with the most files:".into());
        for f in &s.busiest_folders {
            lines.push(format!("  {:>8} files  {:>9}  {}/", f.files, size(f.bytes), f.name));
        }
    }
    if s.skipped_links + s.unreadable > 0 {
        lines.push(format!("{} links skipped, {} unreadable", s.skipped_links, s.unreadable));
    }
    lines.join("\n")
}

/// One line about what a run did to one item.
fn describe(r: &SyncResult) -> String {
    let mut parts = Vec::new();
    match r.state.as_str() {
        "ok" => parts.push(format!(
            "uploaded {} ({}), {}",
            r.uploaded.unwrap_or(0),
            size(r.uploaded_bytes.unwrap_or(0)),
            history_words(r.replaced.unwrap_or(0), r.removed.unwrap_or(0), "moved")
        )),
        "waiting" => parts.push("waiting for Google Drive to be reachable".to_string()),
        "held" => parts.push("newly added; left for 'offsite sync' or 10 minutes after adding".to_string()),
        "skipped" => {}
        other => parts.push(r.error.clone().unwrap_or_else(|| other.to_string())),
    }
    for d in &r.drives {
        let what = match d.state.as_str() {
            "ok" => "new version stored".to_string(),
            "failed" => d.error.clone().unwrap_or_else(|| "failed".to_string()),
            other => other.to_string(),
        };
        parts.push(format!("{}: {what}", d.drive));
    }
    format!("{}: {}", r.name, parts.join("; "))
}

/// How many old copies went (or would go) to history, and why.
fn history_words(replaced: u64, deleted: u64, verb: &str) -> String {
    if replaced + deleted == 0 {
        return "nothing to history".to_string();
    }
    format!("{} old copies {verb} to history ({replaced} replaced, {deleted} deleted)", replaced + deleted)
}

fn or_never(stamp: &str) -> &str {
    if stamp.is_empty() {
        "never"
    } else {
        stamp
    }
}

/// A drive with whether it is plugged in right now.
#[derive(Serialize)]
struct DriveRow {
    #[serde(flatten)]
    drive: drives::Drive,
    connected: bool,
}

impl App<'_, '_> {
    fn drive_rows(&self) -> Result<Vec<DriveRow>> {
        let known = drives::load(&self.ctx.home)?;
        Ok(known.into_iter().map(|drive| DriveRow { connected: self.ctx.store.exists(&drive.store_path()), drive }).collect())
    }

    /// Settings for commands that only work with external drives, so they
    /// also run before Google Drive has been set up.
    fn drive_config(&self) -> Result<Config> {
        config::load_unchecked(&self.config_path, &self.ctx.home)
    }

    fn drive(&mut self, command: DriveCommand) -> Result<i32> {
        let home = self.ctx.home.clone();
        match command {
            DriveCommand::Add { path, name, password_stdin } => {
                let password = self.new_password(password_stdin, "the backups on this drive")?;
                let (drive, created) = drives::add(&home, self.ctx.store, self.ctx.secrets, &path, name.as_deref(), &password)?;
                let text = format!(
                    "{} the backup store in {}; '{}' will be backed up to whenever it is plugged in",
                    if created { "created" } else { "found and opened" },
                    drive.store_path().display(),
                    drive.name
                );
                self.emit(json!({"drive": drive, "created": created}), text);
            }
            DriveCommand::List => {
                let rows = self.drive_rows()?;
                let lines: Vec<String> = rows
                    .iter()
                    .map(|d| {
                        format!(
                            "{:<16} {}  {}  last backup: {}{}",
                            d.drive.name,
                            d.drive.path,
                            if d.connected { "connected" } else { "not connected" },
                            or_never(&d.drive.last_backup),
                            if d.drive.last_error.is_empty() { String::new() } else { format!("  PROBLEM: {}", d.drive.last_error) }
                        )
                    })
                    .collect();
                let text = if lines.is_empty() { "no external drive is set up yet".to_string() } else { lines.join("\n") };
                self.emit(&rows, text);
            }
            DriveCommand::Remove { name } => {
                let drive = drives::remove(&home, &name)?;
                let text = format!("stopped using '{}'. The backups on the drive were left in place.", drive.name);
                self.emit(&drive, text);
            }
            DriveCommand::Check { name, read_data } => {
                let config = self.drive_config()?;
                self.say(&format!("checking the backup store on '{name}'"));
                self.engine(&config).check_drive(&name, read_data)?;
                self.emit(json!({"name": name, "ok": true}), format!("the backup store on '{name}' is in order"));
            }
        }
        Ok(0)
    }

    fn snapshots(&mut self, item: Option<String>, drive: Option<String>) -> Result<i32> {
        let config = self.drive_config()?;
        let found = self.engine(&config).snapshots(item.as_deref(), drive.as_deref())?;
        let rows: Vec<serde_json::Value> = found
            .iter()
            .map(|(drive, v)| json!({"drive": drive, "id": v.id, "time": v.time, "series": v.series, "files": v.files, "bytes": v.bytes}))
            .collect();
        let lines: Vec<String> = found
            .iter()
            .map(|(drive, v)| format!("{}  {}  {:<20} {} files, {}  on {drive}", &v.id[..v.id.len().min(8)], v.time, v.series, v.files, size(v.bytes)))
            .collect();
        let text = if lines.is_empty() { "no versions found on a plugged-in drive".to_string() } else { lines.join("\n") };
        self.emit(rows, text);
        Ok(0)
    }

    fn restore(&mut self, item: String, dest: PathBuf, from: Option<String>, at: Option<String>) -> Result<i32> {
        let config = self.drive_config()?;
        let drive = self.engine(&config).restore_from_drive(&item, &dest, from.as_deref(), at.as_deref())?;
        let text = format!("'{item}' restored from '{drive}' to {}", dest.display());
        self.emit(json!({"name": item, "dest": dest, "drive": drive}), text);
        Ok(0)
    }
}

impl App<'_, '_> {
    /// Restore a backup that is on Google Drive but not set up here (a new Mac).
    fn restore_found(&mut self, config: &Config, name: &str, dest: &std::path::Path, password_stdin: bool) -> Result<()> {
        let (unlocked, locked) = {
            let mirror = self.mirror(config);
            if mirror.space(&config.remote_name()).is_none() {
                if let Some(reason) = mirror.sign_in_needed() {
                    return Err(offsite_core::Error::SignInNeeded(reason));
                }
                bail!("Google Drive cannot be reached right now. Try again when this Mac is online.");
            }
            let none = Vec::new();
            let unlocked = mirror.list_dirs(&config.remote, &none).unwrap_or_default().iter().any(|n| n == name);
            let locked = !unlocked
                && mirror
                    .list_dirs(&offsite_core::mirror::join(&config.remote, &["locked"]), &none)
                    .unwrap_or_default()
                    .iter()
                    .any(|n| n == name);
            (unlocked, locked)
        };
        if !unlocked && !locked {
            bail!("No backup named \"{name}\" on Google Drive.");
        }
        let password = if locked {
            if !password_stdin {
                bail!("\"{name}\" is locked. Give its password with --password-stdin.");
            }
            let line = self.ctx.console.read_line();
            Some(line.trim_end_matches(['\r', '\n']).to_string())
        } else {
            None
        };
        self.engine(config).restore_found(name, password.as_deref(), dest)
    }

    /// A locked backup of this name already on Google Drive must open with the
    /// password given: otherwise new uploads would go next to it encrypted with
    /// another key, and neither password would restore all of it. Nothing to
    /// check when Drive cannot be reached or holds no such backup.
    fn check_existing_lock(&self, name: &str, password: &str) -> Result<()> {
        let Ok(config) = self.config() else { return Ok(()) };
        if !config.remote.contains(':') || !self.mirror_present() {
            return Ok(());
        }
        let mirror = self.mirror(&config);
        let none = Vec::new();
        let Some(locked) = mirror.list_dirs(&offsite_core::mirror::join(&config.remote, &["locked"]), &none) else {
            return Ok(());
        };
        if !locked.iter().any(|n| n == name) {
            return Ok(());
        }
        let env = mirror.crypt_env(&offsite_core::mirror::join(&config.remote, &["locked", name]), password)?;
        let root = format!("{}:", offsite_core::mirror::LOCK_REMOTE);
        if !mirror.list_dirs(&root, &env).unwrap_or_default().iter().any(|d| d == "current") {
            bail!("The password does not open the backup of \"{name}\" that is already on Google Drive.");
        }
        Ok(())
    }

    /// When Google Drive already holds a backup under this item's name (a
    /// folder restored on a new Mac), record the files it already has as
    /// backed up. Returns how many; nothing is ever lost by finding none.
    fn adopt(&self, item: &items::Item, local: &offsite_core::ignore::Files, password: Option<&str>) -> usize {
        let Ok(config) = self.config() else { return 0 };
        if !self.mirror_present() {
            return 0;
        }
        let mirror = self.mirror(&config);
        let (at, env) = match password {
            Some(password) => match mirror.crypt_env(&offsite_core::mirror::join(&config.remote, &["locked", &item.name]), password) {
                Ok(env) => (format!("{}:current", offsite_core::mirror::LOCK_REMOTE), env),
                Err(_) => return 0,
            },
            None => (offsite_core::mirror::join(&config.remote, &[&item.name]), Vec::new()),
        };
        let Ok(Some(remote)) = mirror.list_files(&at, &env) else { return 0 };
        let seeded = items::seed_manifest(local, &remote);
        if seeded.is_empty() || items::save_manifest(&self.ctx.home, &item.name, &seeded).is_err() {
            return 0;
        }
        seeded.len()
    }

    fn discover(&mut self) -> Result<i32> {
        let config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        let google = if config.remote.contains(':') && self.mirror_present() {
            offsite_core::discover::on_google_drive(self.mirror(&config).as_ref(), &config.remote)?
        } else {
            None
        };
        let drives = offsite_core::discover::on_drives(&self.engine(&config).snapshots(None, None)?);
        let mut text = Vec::new();
        match &google {
            None => text.push("Google Drive: not reachable or not signed in".to_string()),
            Some(found) if found.is_empty() => text.push("Google Drive: no backups".to_string()),
            Some(found) => {
                for f in found {
                    let what = if f.locked { "locked".to_string() } else { format!("{} earlier versions", f.versions.len()) };
                    text.push(format!("Google Drive: {} ({what})", f.name));
                }
            }
        }
        for drive in &drives {
            for series in &drive.items {
                text.push(format!("{}: {} ({} versions, latest {})", drive.drive, series.name, series.snapshots, series.latest));
            }
        }
        self.emit(json!({"google_drive": google, "drives": drives}), text.join("\n"));
        Ok(0)
    }

    fn schedule_installed(&self) -> bool {
        #[cfg(feature = "launchd")]
        return schedule::installed(&self.ctx.agents_dir);
        #[cfg(not(feature = "launchd"))]
        false
    }

    /// The App Store build has no iPhone backup: `status` keeps the same shape.
    #[cfg(not(feature = "phone"))]
    fn phone_status(&self, _config: &Config) -> (serde_json::Value, Option<String>) {
        let value = json!({"last_backup": 0, "scope": "", "udid": "", "connected": false, "last_upload": 0, "drives": {}});
        (value, None)
    }
}

/// The keychain entry with the App Store build's Google refresh token.
#[cfg(not(feature = "rclone"))]
const GOOGLE_TOKEN: &str = "google:token";

/// The Drive API with this sign-in. Development builds can point it at a
/// local stand-in for Google (OFFSITE_GOOGLE_TOKEN_URL, OFFSITE_DRIVE_API_URL).
#[cfg(not(feature = "rclone"))]
fn google_api(client_id: &str, token: &str) -> offsite_core::gdrive::http::HttpDrive {
    use offsite_core::gdrive::{auth::GoogleAuth, http::HttpDrive};
    let mut auth = GoogleAuth::new(client_id, token);
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("OFFSITE_GOOGLE_TOKEN_URL") {
        auth = auth.with_token_url(&url);
    }
    #[allow(unused_mut)]
    let mut api = HttpDrive::new(auth);
    #[cfg(debug_assertions)]
    if let Ok(url) = std::env::var("OFFSITE_DRIVE_API_URL") {
        api = api.with_bases(&url, &url.replace("/drive/v3", "/upload/drive/v3"));
    }
    api
}

#[cfg(not(feature = "rclone"))]
impl App<'_, '_> {
    fn login(&mut self, args: LoginArgs) -> Result<i32> {
        use offsite_core::gdrive::api::DriveApi;
        let mut config = config::load_unchecked(&self.config_path, &self.ctx.home)?;
        if args.token_stdin {
            let Some(client_id) = args.client_id else { bail!("--token-stdin needs --client-id.") };
            let token = self.ctx.console.read_line().trim().to_string();
            if token.is_empty() {
                bail!("No sign-in token came on standard input.");
            }
            if let Err(err) = google_api(&client_id, &token).quota() {
                let reason = match err {
                    offsite_core::Error::SignInNeeded(reason) => reason,
                    other => other.to_string(),
                };
                bail!("Google did not accept the sign-in: {reason}");
            }
            self.ctx.secrets.store(GOOGLE_TOKEN, &token)?;
            config.google_client_id = client_id;
        } else if config.google_client_id.is_empty() || self.ctx.secrets.get(GOOGLE_TOKEN).is_err() {
            bail!("Not signed in to Google yet. Sign in from the Offsite app.");
        }
        config.remote = format!("gdrive:{}", args.folder);
        config::save(&config, &self.config_path)?;
        self.emit(json!({"remote": config.remote, "signed_in": true}), format!("Signed in. Files go to the Drive folder \"{}\".", args.folder));
        Ok(0)
    }
}
