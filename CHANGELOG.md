# Changelog

All notable changes to this project are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.2.1] - 2026-12-11

### Added
- Release workflow: publishes the command-line program (Apple silicon and
  Intel) and the menu bar app with checksums, on a version tag or by hand.
- `app/scripts/release-signed.sh` builds the menu bar app, signs it with
  Developer ID, notarizes it and staples the ticket.

### Changed
- The menu bar app is signed with Developer ID and notarized by Apple, so
  macOS opens it without the "Open Anyway" step.
- The app and the engine inside it are universal (Apple silicon and Intel).

## [0.2.0] - 2026-12-09

First public version.

### Added
- `offsite` command-line program and its engine library, written in Rust.
- Google Drive mirror through rclone, with 30 days of history for changed and
  deleted files, and locked (encrypted) items.
- External-drive backups with earlier versions, in restic's format, written by
  the rustic library.
- Hourly runs and runs when a known drive is plugged in, through launchd.
- iPhone backup over USB with the built-in idevice engine, and pymobiledevice3
  as a fallback. Optional readable WhatsApp archive.
- Preview before the first backup, `.offsiteignore` files and built-in ignore
  rules for caches and build output.
- Menu bar app: panel with live progress, file preview, Settings and Restore
  windows.

[Unreleased]: https://github.com/mrtrkmn/offsite/compare/v0.2.1...HEAD
[0.2.1]: https://github.com/mrtrkmn/offsite/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/mrtrkmn/offsite/releases/tag/v0.2.0
