## What this changes

<!-- One or two sentences. Link the issue: Fixes #123 -->

## How it was tested

- [ ] `cargo test`
- [ ] `cargo clippy --all-targets`
- [ ] `swift test` in `app/Kit` (if the app changed)
- [ ] On real hardware (say what):

## Data safety

- [ ] This cannot delete, overwrite or expose data at a destination, or the
      risk is explained below and covered by a test.
- [ ] No password or secret ends up in a file, log or command line.
- [ ] `CHANGELOG.md` updated under "Unreleased", if users will notice.
