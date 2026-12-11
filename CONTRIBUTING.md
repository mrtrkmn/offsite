# Contributing to Offsite

Thanks for helping. Offsite handles people's only copies of their files, so
changes are judged first on whether they can lose data.

## Ways to help

- **Test on real hardware.** The iPhone backup and the WhatsApp archive have
  not run against a real device yet (see the status table in the
  [README](README.md#project-status)).
  A report of what happened on your Mac and phone is worth more than most code.
  Use a throwaway data folder (`OFFSITE_HOME=/tmp/offsite-test`) and a test
  Drive folder name.
- **Report bugs** with the issue form. Include `offsite --version`, your macOS
  version, the command you ran and its output (run it with `--json` if the
  text output is unclear). Remove file names you do not want to share.
- **Send pull requests** for open issues. For anything larger than a small fix,
  open an issue first so we can agree on the approach.

## Setting up

```bash
brew install rust rclone restic
git clone https://github.com/mrtrkmn/offsite.git
cd offsite
cargo test
(cd app/Kit && swift test)
```

`cargo test` runs extra checks against the real `rclone` and `restic` when they
are installed. None of the tests touch your Google account, your drives or a
phone.

## Rules the code keeps

A pull request must not break any of these. Each has tests; add one if your
change touches the area.

- Nothing unencrypted from the phone leaves the Mac. A failed or stale backup
  is never sent anywhere.
- Passwords never appear on a command line or in a file.
- A missing or suddenly empty source folder never empties a destination.
- Replaced and deleted files go to history or stay in earlier versions.
- A store on a drive is created only by `drive add` and never replaced; only
  the `offsite` folder on a drive is touched.
- An unreachable destination is skipped and caught up later, not an error.
- The app holds no sync logic. It runs the engine and shows its `--json`
  output.

## Code layout

- `crates/offsite-core`: the engine. Outside programs sit behind one trait
  each (`Mirror`, `Store`, `Phone`, `Secrets`), and every child process starts
  in `runner.rs`, so tests can replace them.
- `crates/offsite`: the command-line program. If you add a command, give it
  `--json` output; the app depends on it.
- `app/Kit`: the app's logic, tested with `swift test`. `app/Offsite`: SwiftUI
  views only.

## Pull requests

- Keep each pull request to one change, with tests.
- Run `cargo test`, `cargo clippy --all-targets` and, if you touched the app,
  `swift test` in `app/Kit`.
- Write user-facing text (messages, README) in plain words. Say what happened
  and what to do next.
- Update `CHANGELOG.md` under "Unreleased" for anything a user would notice.

By contributing you agree that your work is released under the project's
license, GPL-3.0-or-later.

## Releasing

A release is made in two halves. [The release workflow](.github/workflows/release.yml)
runs the tests, builds the command-line program for Apple silicon and Intel,
checks that the menu bar app builds, and creates a **draft** release with the
program and its checksum. The maintainer's Mac then adds the menu bar app,
signed with Developer ID and notarized, and its update feed, and publishes
the release. The release notes come from the version's section in
`CHANGELOG.md`.

1. Set the new version in `Cargo.toml` (`[workspace.package]`), run
   `cargo build` so `Cargo.lock` follows, and move the "Unreleased" entries in
   `CHANGELOG.md` under a new `## [X.Y.Z] - YYYY-MM-DD` heading.
2. Commit that on `main` and push.
3. Start the release, either way:
   - push a tag: `git tag vX.Y.Z && git push origin vX.Y.Z`
   - or open **Actions → Release → Run workflow** and enter `X.Y.Z`. The
     tag is created when the release is published.
4. When the workflow has created the draft, run on the Mac:

   ```bash
   app/scripts/release-signed.sh X.Y.Z && app/scripts/publish-release.sh X.Y.Z
   ```

   The first builds, signs and notarizes the app and writes `dist/appcast.xml`.
   The second uploads both with a `SHA256SUMS.txt` that covers every file,
   checks that the update feed moves forward, and publishes the release.

Every release goes through these two scripts, even one that only changes the
command-line program. Installed apps look for updates at
`releases/latest/download/appcast.xml`, so the latest release must always
carry one.

The scripts need, once per Mac: a "Developer ID Application" certificate for
team 27V483ZGBX, notary credentials saved as `offsite-notary` (see the top of
`release-signed.sh`), and the Sparkle signing key in the login keychain. Keep
a copy of that key in a password manager
(`generate_keys -x <file>`, then delete the file): without it no update can
be signed, and installed copies stop updating.

A version with a suffix, such as `0.3.0-beta.1`, is published as a
pre-release; installed apps do not see it. The workflow stops if the version
does not match `Cargo.toml` or the tag already exists.

### The App Store version

The sandboxed "Offsite (App Store)" target is built and uploaded from the
Mac, with everything committed:

```bash
ASC_KEY_ID=<key id> ASC_ISSUER_ID=<issuer id> app/scripts/release-appstore.sh X.Y.Z --upload
```

The script archives the app, exports the installer package, checks what is
inside it (sandbox and engine entitlements, the Google client ID, no Sparkle,
the version, the signatures) and only then uploads it. After the upload it
tags the commit it built `appstore-X.Y.Z-<build>`; push that tag. Without
`--upload` it stops after the check, and
`app/scripts/release-appstore.sh --check <.pkg> X.Y.Z` checks a package again.

It needs an App Store Connect API key with the Admin role, saved as
`~/.appstoreconnect/private_keys/AuthKey_<key id>.p8`: an App Manager key
cannot use Apple's cloud signing certificates. The store texts, screenshots
and review notes are in `app/AppStore/`; its README says how to make the
screenshots again.

## Conduct

Be kind and specific. Harassment and personal attacks are not accepted in
issues, pull requests or anywhere else in the project. The maintainer may
remove such content and block its author.
