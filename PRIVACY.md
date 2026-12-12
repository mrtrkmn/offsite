# Privacy

Offsite runs entirely on your Mac. It has no server and no analytics, and it
does not collect any data: its author receives nothing from it. This applies
to both versions, the direct download and the Mac App Store version. The same
policy is published at <https://offsite.mrturkmen.com/en/privacy/>, and in
Turkish at <https://offsite.mrturkmen.com/privacy/>.

- **Your files** go only to the destinations you set up: your own Google
  Drive and the external drives you add. Folders you lock are encrypted on
  your Mac before they are uploaded or written to a drive.
- **Google Drive.** When you sign in, Offsite receives permission to see and
  manage only the files and folders it created itself in your Google Drive
  (`drive.file`). It uses that to upload the folders you chose, keep earlier
  versions of them, and download them again when you ask. It cannot see the
  rest of your Drive.
  - *Mac App Store version:* Offsite signs in with its own Google client. The
    sign-in token is kept in the macOS keychain and is sent only to Google.
    The app talks only to Google (`accounts.google.com`,
    `oauth2.googleapis.com`, `www.googleapis.com`).
  - *Direct download:* Offsite signs in through rclone. The sign-in token is
    kept on your Mac in rclone's settings file and is sent only to Google. To
    find updates, the app reads a file from GitHub, which sees your IP address
    as with any download.
- **Passwords** for locked folders, external drives and (in the direct
  download) the iPhone backup are kept in the macOS keychain and never sent
  anywhere.

Offsite's use of information received from Google APIs adheres to the
[Google API Services User Data Policy](https://developers.google.com/terms/api-services-user-data-policy),
including the Limited Use requirements.

To withdraw access, remove Offsite at
<https://myaccount.google.com/permissions>.
