# App Store text and pictures

What is entered in App Store Connect for the Mac App Store version, kept in
fastlane `deliver`'s layout. Turkish (`tr`) is the primary language, English
(`en-US`) the second. `app/scripts/test-store-metadata.sh` checks both.

- `metadata/<language>/*.txt`: name, subtitle, keywords, texts and addresses.
- `review_notes.txt`: the notes for App Review (English).
- `screenshots/<language>/*.png`: 2880×1800, no transparency. The first one is
  the cover.

## Making the screenshots again

1. Build the App Store target without the sandbox, so that it can run the
   stand-in engine:

   ```sh
   xcodebuild -project app/Offsite.xcodeproj -scheme "Offsite (App Store)" -configuration Debug \
     -derivedDataPath app/build-shots CODE_SIGN_IDENTITY=- CODE_SIGN_ENTITLEMENTS= \
     ENABLE_APP_SANDBOX=NO DEVELOPMENT_TEAM= OTHER_CODE_SIGN_FLAGS= build
   ```

2. Draw the four views at 3x. `FAKE_DEMO_DIR` is a folder holding the demo
   items: `Belgeler/`, `Projeler/`, `Özel/` and a file `Notlar.md` for
   Turkish; `Documents/`, `Projects/`, `Private/` and `Notes.md` for English,
   which also needs `FAKE_LANG=en`, `-AppleLanguages '(en)' -AppleLocale en_US`
   and the item `Documents` for the restore window.

   ```sh
   A=app/build-shots/Build/Products/Debug-appstore/Offsite.app/Contents/MacOS/Offsite
   export OFFSITE_ENGINE=$PWD/app/scripts/demo-engine FAKE_APPSTORE=1 FAKE_DEMO_DIR=<folder>
   $A --render-panel 1-panel.png --scale 3 -AppleLanguages '(tr)' -AppleLocale tr_TR
   FAKE_PROGRESS=1 $A --render-panel 2-progress.png --scale 3 -AppleLanguages '(tr)' -AppleLocale tr_TR
   $A --render-find 3-find.png --scale 3 -AppleLanguages '(tr)' -AppleLocale tr_TR
   $A --render-restore 4-restore.png Belgeler --scale 3 -AppleLanguages '(tr)' -AppleLocale tr_TR
   ```

3. In PhotoCraft, for each: a 2880×1800 document; a linear gradient fill
   layer from `#0d3a9c` to `#4aa6f4` at 20°; the drawing placed on the right
   (scale 100%, 90% for the running backup, 95% for Find Backups), about 180
   px from the right edge and centred vertically, with a drop shadow
   (`#001a4d`, 45%, 90°, distance 40, size 120); the headline in System Font,
   weight 700, 112 pt, white, at x 180; the line under it in System Font,
   weight 400, 54 pt, `#dbe9ff`, about 40 px below the headline. The cover
   also has the app icon (`app/icon/icon-final.png` at 28%, centred at
   (323, 560), shadow `#001a4d` 35%, distance 16, size 40) and a footer in
   System Font, weight 600, 40 pt, `#bcd6ff`, at (180, 1560). Save as PNG.

| File | Turkish | English |
|---|---|---|
| `1-backups.png` (cover) | Seçtiğin klasörler yedekte / Kendi Google Drive’ında ve harici disklerinde. / Ücretsiz ve açık kaynak | Your folders, backed up / To your own Google Drive and external drives. / Free and open source |
| `2-locked.png` | Kilitli klasörler parolanla açılır / Dosyalar Mac’inden çıkmadan önce şifrelenir. | Locked folders stay private / Encrypted on your Mac before they leave it. |
| `3-new-mac.png` | Yeni Mac’e yedeklerinle geç / Var olan yedeklerini bul, geri yükle. | Your backups, / on your new Mac / Find your backups and bring them back. |
| `4-versions.png` | Eski sürümler saklanır / Dünkü ya da geçen ayki hâlini geri yükle. | Earlier versions, kept / Restore yesterday’s copy, or last month’s. |
