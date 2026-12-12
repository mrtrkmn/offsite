<p align="center">
  <img src="docs/assets/banner.png" alt="Offsite: Mac folders and iPhone backups on Google Drive and external drives" width="100%">
</p>

<p align="center">
  <a href="LICENSE"><img alt="License: GPL-3.0-or-later" src="https://img.shields.io/badge/license-GPL--3.0--or--later-blue"></a>
  <img alt="Platform: macOS 14+" src="https://img.shields.io/badge/platform-macOS%2014%2B-lightgrey">
  <img alt="Engine: Rust" src="https://img.shields.io/badge/engine-Rust-orange">
  <img alt="App: SwiftUI" src="https://img.shields.io/badge/app-SwiftUI-informational">
  <img alt="Status: early" src="https://img.shields.io/badge/status-early-yellow">
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#command-reference">Commands</a> ·
  <a href="CONTRIBUTING.md">Contributing</a> ·
  <a href="README.tr.md">Türkçe</a>
</p>

Offsite keeps chosen Mac folders and an encrypted iPhone backup (WhatsApp
included) on Google Drive and on external drives. It is one command-line
program, `offsite`, with a small menu bar app on top that only runs it and
shows what it reports.

- **Google Drive** gets a readable copy of each folder. Files you change or
  delete move to a dated history folder there and stay for 30 days.
- **External drives** get an encrypted backup with earlier versions (hourly
  for a day, daily for a month, monthly for a year), for when Google Drive is
  out of reach.
- **The iPhone** is backed up the way Finder does it, encrypted by the phone
  itself, and that backup goes to both.

A destination that cannot be reached (no internet, drive unplugged) is skipped
and catches up on the next run. That is not an error.

<p align="center">
  <img src="docs/screenshots/panel-light.png" alt="The menu bar panel" width="340">
  &nbsp;&nbsp;
  <img src="docs/screenshots/panel-progress-light.png" alt="The panel during a backup" width="340">
</p>

## Contents

- [Project status](#project-status)
- [Features](#features)
- [Install](#install)
- [Quick start](#quick-start)
- [Sync Mac folders](#sync-mac-folders)
- [External drives](#external-drives)
- [Run automatically](#run-automatically)
- [iPhone](#iphone)
- [Settings](#settings)
- [How your data is protected](#how-your-data-is-protected)
- [How it works](#how-it-works)
- [Repository layout](#repository-layout)
- [Command reference](#command-reference)
- [Development](#development)
- [Contributing](#contributing)
- [License and credits](#license-and-credits)

## Project status

Offsite is **early software**. It is used by its author and has not had a
release yet. What has been checked against the real thing:

| Part | State |
|---|---|
| Rust engine | 151 automated tests, including runs against the real `rclone` and `restic` programs |
| Google Drive mirror | Checked against a real Google account: sign-in, upload, history, restore, locked items |
| External-drive store | Checked on a real USB drive: two versions, restore of the latest and an earlier one, unmount and catch-up. `restic` reads and restores the store in an automated test |
| Hourly and drive-plugged-in runs | Checked through `launchd`: a scheduled run synced to Drive and stored a version on the drive |
| Menu bar app | Builds, launches and quits. Its logic has 14 tests against the real engine. Not yet clicked through by hand |
| iPhone backup | Written, **not yet run against a real iPhone** |
| WhatsApp readable archive | Written, **not yet run against a real backup** |

Do not trust it with the only copy of anything yet. Reports from real
hardware are the most useful contribution right now (see
[CONTRIBUTING.md](CONTRIBUTING.md)).

## Features

**Folders**
- One-way sync, Mac to destinations. Removing a folder from the list leaves
  its copies where they are.
- A preview before the first backup: file count, total size, the largest
  ignored folders and the busiest folders.
- `.offsiteignore` files with the full `.gitignore` syntax, plus built-in
  rules for caches and build output (`node_modules/`, `.venv/`,
  `DerivedData/`, `target/` beside a `Cargo.toml`, and more).
- Locked items: file contents and names encrypted with rclone's `crypt`
  before they leave the Mac.

**Destinations**
- Google Drive through [rclone](https://rclone.org), with access limited to
  the files Offsite creates (`drive.file`).
- External drives as an encrypted [restic](https://restic.net)-format store,
  written by the [rustic](https://github.com/rustic-rs/rustic) library. It
  stays readable with plain `restic`, without Offsite.

**iPhone**
- Full encrypted backup over USB with the built-in engine
  ([idevice](https://github.com/jkcoxson/idevice)), or
  [pymobiledevice3](https://github.com/doronz88/pymobiledevice3) as a
  fallback.
- Optional readable WhatsApp archive (HTML and JSON) through
  [WhatsApp-Chat-Exporter](https://github.com/KnugiHK/WhatsApp-Chat-Exporter).

**Running it**
- Hourly, and whenever a known external drive is plugged in (`launchd`).
- Live progress: item, phase, files and bytes, speed and time left, in the
  terminal, the panel and the menu bar icon.
- Every command takes `--json`.

## Install

**Download**

Get the latest release from the
[Releases page](https://github.com/mrtrkmn/offsite/releases/latest):

- `Offsite-<version>-macos.zip`: the menu bar app, signed with Developer ID
  and notarized by Apple. Unpack it and move `Offsite.app` to `/Applications`.
  The engine is inside the app.
- `offsite-<version>-macos-universal.tar.gz`: the command-line program on its
  own.

Both run on Apple silicon and Intel Macs with macOS 14 or later. Google Drive
also needs [rclone](https://rclone.org): `brew install rclone`.

From 0.3.0 on the app updates itself: it looks for a new version once a day
and asks before it installs one. If you have 0.2.x, download 0.3.0 once. The
app speaks English and Turkish and follows the language of your Mac.

**Build from source**

**Requirements**

- macOS 14 (Sonoma) or later
- [rclone](https://rclone.org) for Google Drive: `brew install rclone`
- [Rust](https://www.rust-lang.org/tools/install), a recent stable toolchain:
  `brew install rust` or `rustup`
- Xcode, only for the menu bar app
- Optional: `restic` (`brew install restic`) to open drive backups without
  Offsite, and for the cross-check tests

**Build**

```bash
git clone https://github.com/mrtrkmn/offsite.git
cd offsite
cargo build --release
```

The program is now at `target/release/offsite`. Copy it somewhere on your
`PATH`, for example `cp target/release/offsite /usr/local/bin/`.

**Menu bar app**

```bash
xcodebuild -project app/Offsite.xcodeproj -scheme Offsite -configuration Release -derivedDataPath app/build \
  CODE_SIGN_IDENTITY=- DEVELOPMENT_TEAM= OTHER_CODE_SIGN_FLAGS= ENABLE_HARDENED_RUNTIME=NO build
```

The app ends up at `app/build/Build/Products/Release/Offsite.app`. Move it to
`/Applications`. Its build step compiles the engine and puts it inside the app
at `Contents/Helpers/offsite`. To sign it with your own identity, set your
team in Xcode; without a stable signature macOS asks for keychain access again
after every rebuild, which scheduled runs cannot answer.

**Mac App Store**

A Mac App Store version is on its way. It backs up folders to Google Drive and
external drives, keeps earlier versions and locked folders, and finds and
restores backups on a new Mac. It has no iPhone backup and no command-line
tool. It backs up every hour while it is open, and asks once whether to open at
login. It signs in to Google with its own client and keeps its backups in a
separate Drive folder, "Offsite", and on drives in a folder named
`offsite-appstore`.

The two versions cannot run on the same Mac. To move to the App Store version,
first turn off **Sync every hour, and when a drive is plugged in** in Offsite's
settings (or run `offsite schedule remove`), then quit Offsite and move it to
the Trash. The App Store version cannot see this version's backups (Google
shows it only the files it made), so its first backup uploads everything again
and needs that much free Drive space a second time. Backups made by this
version stay where they are: restore them with rclone, or with this version on
a Mac where the App Store version is not installed. More on the
[support page](https://offsite.mrturkmen.com/en/support/).

## Quick start

```bash
offsite login --folder macOS          # Google sign-in; everything goes into the Drive folder "macOS"
offsite folder add --dry-run ~/Documents   # look first: nothing is registered
offsite folder add ~/Documents
offsite sync                          # first backup
offsite drive add /Volumes/MyDrive    # optional: an external drive, asks for a password
offsite schedule install              # every hour, and when the drive is plugged in
```

In the app the same steps are buttons. Click a folder in the panel to see what
is backed up from it. Rest the pointer on a file to get a preview beside the
panel; click it to open the file.

## Sync Mac folders

```bash
offsite folder add ~/Documents          # shows a preview: files, size, how many are ignored
offsite folder preview Documents        # files, size, largest ignored folders, busiest folders
offsite folder add ~/Private --lock     # asks for a password; encrypted before upload
offsite sync --dry-run                  # per item: uploads, what moves to history, which drives get a version
offsite sync                            # do it now
offsite status                          # includes one line about a sync that is running
offsite folder files Documents [SUBFOLDER]   # what is backed up, one level at a time
offsite folder restore Documents ~/Restored
offsite discover                        # backups on Drive and plugged-in drives, also those not set up on this Mac
```

**On a new Mac.** After signing in to the same Google account and adding
the same drives, `offsite discover` lists what is there even though nothing
is set up yet. `offsite folder restore NAME DEST` brings a Drive backup back
(`--password-stdin` for a locked one) and `offsite restore NAME DEST --from
DRIVE` one from a drive.

**Look before the first backup.** `folder add --dry-run PATH` and
`folder preview NAME` print the file count, total size, how many things are
ignored, the 10 largest ignored folders with their sizes and the 10 top-level
folders with the most files. Ignored folders are sized but not searched;
`--fast` skips the sizing. Scheduled runs leave a new item alone until you run
`offsite sync` yourself or 10 minutes pass, so there is time to set ignore
rules.

**Ignore files.** Put a `.offsiteignore` in a synced folder or any subfolder.
It uses the `.gitignore` syntax, including `!` to bring a path back.
`offsite ignore` shows (and creates) the file with the rules for all items.

Built-in rules skip system clutter, temporary files and folders that can be
rebuilt: `node_modules*/`, `.venv*/`, `__pycache__/`, `.cache/`,
`DerivedData/`, `**/.claude/worktrees/`, `.worktrees/`, `Pods/`, `.build/`,
`.swiftpm/`, `.gradle/`, `.dart_tool/`, `.next/`, `.nuxt/`, `.expo/`,
`.turbo/`, `.pytest_cache/`, `.mypy_cache/`, `.ruff_cache/`, `.tox/`,
`*.noindex/`, and `target/` when it holds a `CACHEDIR.TAG` file or sits beside
a `Cargo.toml`.

- `.git/` folders **are** backed up, since unpushed history cannot be rebuilt.
  Add `.git/` to skip them.
- `!Pods/` brings a default back; `folder add --no-default-ignores` turns the
  built-in rules off for one item.
- As in git, a file inside an ignored folder cannot be re-included, and a
  pattern with a slash at the start or in the middle only matches from the
  item's top folder. Write `**/name/` to match at any depth.

**Locked items.** `--lock` encrypts file contents and names with rclone's
`crypt`. Locked items sit under `locked/` in your Drive folder with unreadable
names and can only be opened through `offsite folder restore`. The password
is kept in the macOS keychain. **A lost password means lost files.**

**Sign-in.** `login` uses rclone's Google sign-in, limited to files Offsite
creates. For large uploads, use your own Google client ID
([how to make one](https://rclone.org/drive/#making-your-own-client-id)):

```bash
offsite login --client-id YOUR_ID          # asks for the secret without showing it
offsite login --client-id YOUR_ID --client-secret-stdin < secret.txt
offsite login --browser Safari             # open the sign-in page in that browser
offsite login --no-browser                 # print the link instead
```

The secret reaches rclone through its environment, never its command line.
`--client-id` also moves an existing sign-in to the new ID. A first sign-in
that fails leaves nothing half-made behind.

**Progress.** While a sync runs, the engine rewrites `progress.json` in the
data folder about once a second and removes it at the end. It holds the item
("item 1 of 3"), the phase (looking for changes, checking what is already on
Drive, uploading, storing a version, finishing), files and bytes done of the
real totals, 30-second average rates, and the time left once the rates settle.
Time left is the larger of a bandwidth estimate and a files-per-second
estimate, because Google Drive creates only a few files per second.
`offsite progress [--json]` prints it.

## External drives

```bash
offsite drive add /Volumes/NAME         # asks for a password; creates the folder "offsite" on the drive
offsite drive list
offsite drive check NAME                # verify the store
offsite drive remove NAME               # forget the drive; its backups stay on it
offsite snapshots [ITEM]                # earlier versions on plugged-in drives
offsite restore ITEM DEST [--from NAME] [--at ID]
offsite sync --to drive                 # or --to gdrive, to limit a run
```

Offsite only ever touches the `offsite` folder on a drive. It never formats or
erases a drive and never replaces an existing store. Everything in the store
is encrypted with the drive's password, which is kept in the keychain. **A
lost password means that drive's backups cannot be opened.**

The store stays readable without Offsite:

```bash
restic -r /Volumes/NAME/offsite snapshots
```

It is verified after the first backup and monthly, and thinned out weekly.
Use a drive formatted APFS or Mac OS Extended.

## Run automatically

```bash
offsite schedule install    # every hour, and whenever a drive is plugged in
offsite schedule remove
```

Every hour, Offsite syncs all items to whatever destinations it can reach and
backs up the iPhone if it is connected and the last backup is older than 20
hours. When a volume is mounted, only external drives are backed up, and only
if a set-up drive has appeared since the last run, so mounting a disk image
does nothing. Output goes to `~/Library/Logs/offsite.log`.

## iPhone

```bash
offsite init        # choose the phone; turns on backup encryption and keeps the password in the keychain
offsite doctor      # check that everything is ready
offsite run         # back up the phone, then send the backup to the destinations
```

Connect the iPhone by cable, unlock it and tap **Trust**. Other commands:
`backup` (to this Mac only), `upload` (send the backup already on this Mac),
`restore-fetch DEST` (download it from Drive and print the steps to restore it
with Finder).

| | |
|---|---|
| Back up the whole iPhone, WhatsApp chats and media included | Yes |
| Restore the whole iPhone from that backup | Yes, with Finder |
| Back up with only the iPhone, no computer | No. iOS lets only a trusted computer take a backup |
| Restore WhatsApp alone, without restoring the phone | No. iOS restores whole backups only |

A full backup needs free space on the Mac equal to what the phone uses, often
50 to 250 GB (`backup_root` can point to another disk), and the same on each
destination. The first upload can take a day or more; later runs send only
changed files.

**If you lose the backup password, nobody can open the backups.**

**WhatsApp only** (`scope = "whatsapp"`, experimental) keeps WhatsApp's chat
database and drops photos and other media. The phone still sends everything,
so it is no faster; it only saves disk space. It cannot be restored to a phone
and is only useful with the readable archive.

**Readable WhatsApp archive** (optional): install
`pip install whatsapp-chat-exporter iphone_backup_decrypt`, then set
`whatsapp_export = true` and `whatsapp_remote`. Chats are exported to HTML and
JSON. The archive is plain text, so Offsite uploads it only to an rclone
[crypt](https://rclone.org/crypt/) destination unless you set
`allow_plain_whatsapp_upload = true`. In WhatsApp, "End-to-end encrypted
backup" must be off for the export to work.

## Settings

The settings file is `~/Library/Application Support/offsite/config.toml`.
`OFFSITE_HOME` moves the whole data folder.

| Setting | Default | Meaning |
|---|---|---|
| `remote` | | rclone destination such as `gdrive:macOS` (set by `login`) |
| `history_days` | `30` | how long replaced or deleted files stay on Drive |
| `transfers` | `8` | parallel uploads |
| `keep_hourly`, `keep_daily`, `keep_monthly` | `24`, `30`, `12` | earlier versions kept on external drives |
| `udid` | first device | which iPhone (set by `init`) |
| `scope` | `full` | `full` or `whatsapp` |
| `backup_root` | data folder | where the iPhone backup is kept on this Mac |
| `phone_engine` | `idevice` | `idevice` (built in) or `pymobiledevice3` (installed separately) |
| `whatsapp_export` | `false` | build the readable archive |
| `whatsapp_remote` | | destination for the archive |
| `allow_plain_whatsapp_upload` | `false` | allow an unencrypted destination for the archive |

On a machine without a keychain, one password for everything can be given in
the `OFFSITE_PASSWORD` environment variable.

## How your data is protected

- The iPhone encrypts its backup before it reaches the Mac. Offsite refuses to
  back up or send anything while encryption is off.
- A phone backup leaves the Mac only if the backup step just finished and the
  backup reports itself complete and encrypted.
- The copy on Drive is marked complete only after the upload finishes, and
  `restore-fetch` refuses an unmarked copy.
- Replaced or deleted files go to history on Drive or stay in earlier versions
  on drives. Nothing is deleted straight away.
- A source folder that is missing or suddenly empty is never treated as
  "delete everything".
- Passwords live in the keychain. They are never written to a file or put on a
  command line.
- Your files go only to the destinations you set up. Offsite has no server and
  no analytics. See [PRIVACY.md](PRIVACY.md).

## How it works

```mermaid
flowchart LR
    subgraph Mac
        A[Menu bar app<br/>SwiftUI] -- "runs, reads --json" --> E[offsite engine<br/>Rust]
        CLI[Terminal] --> E
        L[launchd<br/>hourly / on mount] --> E
        F[(Chosen folders)] --> E
        P[iPhone over USB] --> E
    end
    E -- "rclone<br/>copy + history" --> G[(Google Drive)]
    E -- "rustic<br/>encrypted versions" --> D[(External drives)]
```

The engine keeps each outside dependency behind one trait, so the rest of the
code and the tests never talk to it directly:

| Trait | Real implementation | File |
|---|---|---|
| `Mirror` | rclone (Google Drive) | `crates/offsite-core/src/mirror.rs` |
| `Store` | rustic (restic format) | `crates/offsite-core/src/store.rs` |
| `Phone` | idevice, or pymobiledevice3 | `crates/offsite-core/src/idevice_phone.rs`, `phone.rs` |
| `Secrets` | macOS keychain | `crates/offsite-core/src/secrets.rs` |

All other programs are started from one place, `runner.rs`, which tests
replace. The app holds no sync logic: it starts the engine, decodes its JSON
and draws the result.

## Repository layout

```text
.
├── crates/
│   ├── offsite-core/         # the engine library: config, ignore rules, mirror, store, phone, schedule
│   │   ├── src/
│   │   ├── helpers/          # optional Python helpers (WhatsApp export, turning on encryption)
│   │   └── tests/
│   └── offsite/              # the `offsite` command-line program (clap); every command takes --json
├── app/
│   ├── Offsite/              # SwiftUI menu bar app (Offsite.app)
│   ├── Kit/                  # Swift package OffsiteKit: runs the engine, holds app state, tested
│   ├── Offsite.xcodeproj
│   ├── icon/                 # the app icon source (VectorCraft, SVG, PNG)
│   └── scripts/              # Xcode build step that bundles the engine
├── docs/
│   ├── assets/               # logo, banner, social preview; editable VectorCraft sources in source/
│   ├── screenshots/
│   └── design/               # earlier icon drafts
├── .github/                  # CI, issue and pull request templates
├── CONTRIBUTING.md
├── SECURITY.md
├── CHANGELOG.md
└── PRIVACY.md
```

## Command reference

Every command accepts `--json`. `offsite --help` and `offsite COMMAND --help`
list all options.

| Command | What it does |
|---|---|
| `login` | Google sign-in through rclone |
| `folder add / preview / list / files / pause / resume / remove / restore` | manage synced folders |
| `sync [--dry-run] [--to gdrive\|drive]` | sync now |
| `status`, `progress` | what is set up; the running sync |
| `ignore` | show and create ignore files |
| `drive add / list / check / remove` | manage external drives |
| `snapshots`, `restore` | versions on drives; restore one |
| `schedule install / remove` | hourly and on-mount runs |
| `init`, `doctor`, `run`, `backup`, `upload`, `restore-fetch` | iPhone |
| `export-whatsapp` | readable WhatsApp archive |

## Development

```bash
cargo test                      # engine; also runs against rclone and restic when installed
(cd app/Kit && swift test)      # the app's logic, against the built engine
cargo clippy --all-targets      # lints
```

[CONTRIBUTING.md](CONTRIBUTING.md) lists the rules the code keeps (for
example, "a missing source folder never empties a destination") and how to
report results from real hardware.

## Contributing

Bug reports, test results on real hardware and pull requests are welcome.
Read [CONTRIBUTING.md](CONTRIBUTING.md) first. Report security problems
privately as described in [SECURITY.md](SECURITY.md), not in a public issue.

## License and credits

Offsite is licensed under the [GNU General Public License v3.0 or later](LICENSE).

Built on [rclone](https://rclone.org) (MIT),
[rustic](https://github.com/rustic-rs/rustic) (Apache-2.0/MIT) with
[restic](https://restic.net)'s store format (BSD 2-Clause),
[idevice](https://github.com/jkcoxson/idevice) (MIT),
[pymobiledevice3](https://github.com/doronz88/pymobiledevice3) (optional
fallback) and
[WhatsApp-Chat-Exporter](https://github.com/KnugiHK/WhatsApp-Chat-Exporter)
(optional).

Offsite is not affiliated with Apple, Google or WhatsApp.
