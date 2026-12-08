# Privacy

Offsite runs entirely on your own Mac. It has no server and no
analytics, and its author receives nothing from it.

- **Google Drive.** When you sign in, Offsite (through rclone) receives
  permission to see and manage only the files and folders it created itself
  in your Google Drive (`drive.file`). It uses that to upload the folders you
  chose, keep earlier versions of them, and download them again when you ask.
  It cannot see the rest of your Drive.
- **Sign-in data.** The sign-in token is kept on your Mac in rclone's settings
  file. It is sent only to Google.
- **Passwords** for locked items, external drives and the iPhone backup are
  kept in the macOS keychain.
- **Your files** go only to the destinations you set up: your Google Drive
  and your external drives.

To withdraw access, remove Offsite at
<https://myaccount.google.com/permissions>.
