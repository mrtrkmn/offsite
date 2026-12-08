# Security policy

Offsite stores passwords in the macOS keychain, encrypts locked items and
drive backups, and moves full iPhone backups around. A bug in any of these can
expose private data, so please report it privately.

## Reporting a vulnerability

Use GitHub's private reporting: open the repository's **Security** tab and
choose **Report a vulnerability**. Do not open a public issue.

Include what you found, how to reproduce it, and which version or commit you
tested. You will get an answer within a week.

## What counts

- A password, token or client secret written to a file, a log, or a command
  line other programs can see
- Unencrypted phone data or locked-item contents leaving the Mac
- A way to make Offsite delete or overwrite data at a destination
- A drive store or Drive copy that cannot be opened with the right password

## Supported versions

Offsite has no release yet. Fixes go to the `main` branch.
