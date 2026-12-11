# App Store text and pictures

What is entered in App Store Connect for the Mac App Store version, kept in
fastlane `deliver`'s layout. `app/scripts/test-store-metadata.sh` checks it.

- `metadata/en-US/*.txt`: name, subtitle, keywords, texts and addresses.
- `review_notes.txt`: the notes for App Review.
- `screenshots/en-US/*.png`: 2880×1800, no transparency.

## Making the screenshots again

1. Build the App Store target without the sandbox, so that it can run the
   stand-in engine:

   ```sh
   xcodebuild -project app/Offsite.xcodeproj -scheme "Offsite (App Store)" -configuration Debug \
     -derivedDataPath app/build-shots CODE_SIGN_IDENTITY=- CODE_SIGN_ENTITLEMENTS= \
     ENABLE_APP_SANDBOX=NO DEVELOPMENT_TEAM= OTHER_CODE_SIGN_FLAGS= build
   ```

2. Draw the four views at 3x in English, with a folder holding `Documents/`,
   `Projects/`, `Private/` and a file `Notes.md` as `FAKE_DEMO_DIR`:

   ```sh
   A=app/build-shots/Build/Products/Debug-appstore/Offsite.app/Contents/MacOS/Offsite
   export OFFSITE_ENGINE=$PWD/app/scripts/demo-engine FAKE_APPSTORE=1 FAKE_LANG=en FAKE_DEMO_DIR=<folder>
   $A --render-panel 1-panel.png --scale 3 -AppleLanguages '(en)' -AppleLocale en_US
   FAKE_PROGRESS=1 $A --render-panel 2-progress.png --scale 3 -AppleLanguages '(en)' -AppleLocale en_US
   $A --render-find 3-find.png --scale 3 -AppleLanguages '(en)' -AppleLocale en_US
   $A --render-restore 4-restore.png Documents --scale 3 -AppleLanguages '(en)' -AppleLocale en_US
   ```

3. In PhotoCraft, for each: a 2880×1800 document with the background
   `#eef2f7`; the drawing placed on the right (scale 100%, 90% for the running
   backup, 95% for Find Backups), 160 px from the right edge and centred
   vertically, with a drop shadow (`#1b2a44`, 22%, 90°, distance 28, size 90);
   the headline in System Font, weight 700, 104 pt, `#1d1d1f`, at (180, 790);
   the line under it in System Font, weight 400, 52 pt, `#6e6e73`, at
   (180, 930). Save as PNG.

| File | Headline | Line under it |
|---|---|---|
| `1-backups.png` | Your folders, backed up | To your own Google Drive and external drives. |
| `2-locked.png` | Locked folders stay private | Encrypted on your Mac before they leave it. |
| `3-new-mac.png` | A new Mac in minutes | Find your backups and bring them back. |
| `4-versions.png` | Earlier versions, kept | Restore yesterday’s copy, or last month’s. |
