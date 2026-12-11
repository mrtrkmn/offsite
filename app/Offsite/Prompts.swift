import AppKit
import OffsiteKit
import ServiceManagement

/// The small system dialogs the app needs: choosing files and typing passwords.
@MainActor
enum Prompts {
    /// Ask for a new password twice. Returns nil when cancelled or unusable.
    static func newPassword(title: String, message: String) -> String? {
        let first = NSSecureTextField(frame: NSRect(x: 0, y: 30, width: 260, height: 22))
        let second = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 22))
        first.placeholderString = String(localized: "Password")
        second.placeholderString = String(localized: "Repeat password")
        let fields = NSView(frame: NSRect(x: 0, y: 0, width: 260, height: 52))
        fields.addSubview(first)
        fields.addSubview(second)
        first.nextKeyView = second

        while true {
            let alert = NSAlert()
            alert.messageText = title
            alert.informativeText = message
            alert.accessoryView = fields
            alert.addButton(withTitle: String(localized: "OK"))
            alert.addButton(withTitle: String(localized: "Cancel"))
            alert.window.initialFirstResponder = first
            NSApp.activate(ignoringOtherApps: true)
            guard alert.runModal() == .alertFirstButtonReturn else { return nil }
            if first.stringValue.isEmpty {
                continue
            }
            if first.stringValue == second.stringValue {
                return first.stringValue
            }
            second.stringValue = ""
            alert.informativeText = String(localized: "The two passwords were not the same. Please type them again.")
        }
    }

    /// Ask for a password that already exists.
    static func existingPassword(title: String, message: String) -> String? {
        let field = NSSecureTextField(frame: NSRect(x: 0, y: 0, width: 260, height: 22))
        let alert = NSAlert()
        alert.messageText = title
        alert.informativeText = message
        alert.accessoryView = field
        alert.addButton(withTitle: String(localized: "OK"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        alert.window.initialFirstResponder = field
        NSApp.activate(ignoringOtherApps: true)
        guard alert.runModal() == .alertFirstButtonReturn, !field.stringValue.isEmpty else { return nil }
        return field.stringValue
    }

    static func chooseFolder(prompt: String, message: String, startAt: String? = nil, files: Bool = false) -> URL? {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = files
        panel.allowsMultipleSelection = false
        panel.canCreateDirectories = true
        panel.prompt = prompt
        panel.message = message
        if let startAt { panel.directoryURL = URL(fileURLWithPath: startAt) }
        NSApp.activate(ignoringOtherApps: true)
        return panel.runModal() == .OK ? panel.url : nil
    }

    static func addFolder(_ model: AppModel) {
        let panel = NSOpenPanel()
        panel.canChooseDirectories = true
        panel.canChooseFiles = true
        panel.allowsMultipleSelection = false
        panel.prompt = String(localized: "Add")
        panel.message = String(localized: "Choose a folder or a file to keep backed up.")
        let lock = NSButton(checkboxWithTitle: String(localized: "Protect with a password (encrypted before upload)"), target: nil, action: nil)
        panel.accessoryView = lock
        panel.isAccessoryViewDisclosed = true
        NSApp.activate(ignoringOtherApps: true)
        guard panel.runModal() == .OK, let url = panel.url else { return }
        let locked = lock.state == .on
        Task { @MainActor in
            // Show what would be backed up before anything is registered.
            guard let preview = await model.previewFolder(url) else { return }
            let alert = NSAlert()
            alert.messageText = String(localized: "Add “\(url.lastPathComponent)”?")
            alert.informativeText = String(localized: "\(Format.files(preview.totalFiles)), \(Format.bytes(preview.totalBytes)), \(preview.ignored) ignored. Ignore rules can still be changed before the first backup.")
            alert.addButton(withTitle: String(localized: "Add"))
            alert.addButton(withTitle: String(localized: "Cancel"))
            NSApp.activate(ignoringOtherApps: true)
            guard alert.runModal() == .alertFirstButtonReturn else { return }
            var password: String?
            if locked {
                password = newPassword(
                    title: String(localized: "Password for “\(url.lastPathComponent)”"),
                    message: String(localized: "The files are encrypted with this password before they are uploaded. It is kept in your keychain. If it is lost, these backups cannot be opened by anyone."))
                if password == nil { return }
            }
            await model.addFolder(url, password: password)
            #if APPSTORE
            if model.status?.items.contains(where: { $0.path == url.path }) == true {
                askToOpenAtLogin()
            }
            #endif
        }
    }

    #if APPSTORE
    /// Backups run only while the app is open, so ask once, after the first
    /// folder is added, whether it should open at login.
    static func askToOpenAtLogin() {
        guard !UserDefaults.standard.bool(forKey: "askedOpenAtLogin") else { return }
        UserDefaults.standard.set(true, forKey: "askedOpenAtLogin")
        guard SMAppService.mainApp.status != .enabled else { return }
        let alert = NSAlert()
        alert.messageText = String(localized: "Open Offsite when you log in, so backups run every hour?")
        alert.addButton(withTitle: String(localized: "Open at Login"))
        alert.addButton(withTitle: String(localized: "Not Now"))
        NSApp.activate(ignoringOtherApps: true)
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        try? SMAppService.mainApp.register()
    }
    #endif

    /// Point an item at its folder's new place (App Store build: the sandbox
    /// only reaches what the person chose).
    static func chooseAgain(_ item: Item, _ model: AppModel) {
        guard let url = chooseFolder(
            prompt: String(localized: "Choose"),
            message: String(localized: "Choose where “\(item.name)” is now."),
            startAt: (item.path as NSString).deletingLastPathComponent, files: true) else { return }
        Task { await model.relink(item, to: url) }
    }

    /// After a backup found elsewhere was restored: back up the folder it went
    /// into under the same name? nil for "Not Now". `lock`: nil when Google
    /// Drive said whether it was locked; otherwise the password choice is
    /// offered, ticked when `lock` is true (Google Drive could not be asked).
    /// The answer then says whether it was ticked.
    static func keepBackingUp(_ name: String, lock: Bool?) -> Bool? {
        let alert = NSAlert()
        alert.messageText = String(localized: "Keep backing up “\(name)” from this folder?")
        var box: NSButton?
        if let lock {
            if lock {
                alert.informativeText = String(localized: "Google Drive could not be checked. If this folder was protected with a password before, keep it protected.")
            }
            let check = NSButton(checkboxWithTitle: String(localized: "Protect with a password (encrypted before upload)"), target: nil, action: nil)
            check.state = lock ? .on : .off
            alert.accessoryView = check
            box = check
        }
        alert.addButton(withTitle: String(localized: "Keep Backing Up"))
        alert.addButton(withTitle: String(localized: "Not Now"))
        NSApp.activate(ignoringOtherApps: true)
        guard alert.runModal() == .alertFirstButtonReturn else { return nil }
        return box?.state == .on
    }

    static func confirmRemove(_ item: Item, _ model: AppModel) {
        let alert = NSAlert()
        alert.messageText = String(localized: "Stop syncing “\(item.name)”?")
        alert.informativeText = String(localized: "Nothing is deleted. The files on this Mac, the copy on Google Drive and the versions on external drives all stay where they are.")
        alert.addButton(withTitle: String(localized: "Stop Syncing"))
        alert.addButton(withTitle: String(localized: "Cancel"))
        NSApp.activate(ignoringOtherApps: true)
        if alert.runModal() == .alertFirstButtonReturn {
            Task { await model.remove(item) }
        }
    }

    static func openIgnoreRules(_ model: AppModel) {
        Task {
            guard let url = await model.ignoreFile() else { return }
            // Opens in TextEdit; the file has no extension.
            let textEdit = URL(fileURLWithPath: "/System/Applications/TextEdit.app")
            _ = try? await NSWorkspace.shared.open([url], withApplicationAt: textEdit, configuration: .init())
        }
    }

    #if APPSTORE
    private static let driveMessage = String(localized: "Choose the external drive. A folder named “offsite-appstore” is created on it. Nothing else on the drive is touched.")
    #else
    private static let driveMessage = String(localized: "Choose the external drive. A folder named “offsite” is created on it. Nothing else on the drive is touched.")
    #endif

    static func addDrive(_ model: AppModel) {
        guard let url = chooseFolder(
            prompt: String(localized: "Use This Drive"),
            message: driveMessage,
            startAt: "/Volumes") else { return }
        let existing = FileManager.default.fileExists(atPath: url.appendingPathComponent("\(Build.storeFolder)/config").path)
        let password = existing
            ? existingPassword(title: String(localized: "Password for the backups on “\(url.lastPathComponent)”"), message: String(localized: "This drive already holds Offsite backups. Enter their password to keep using them."))
            : newPassword(title: String(localized: "Password for “\(url.lastPathComponent)”"), message: String(localized: "Everything stored on the drive is encrypted with this password. It is kept in your keychain. If it is lost, the backups on this drive cannot be opened by anyone."))
        guard let password else { return }
        Task { await model.addDrive(url, password: password) }
    }

    static func setUpPhone(_ model: AppModel) {
        let password = newPassword(
            title: String(localized: "iPhone backup password"),
            message: String(localized: "The iPhone encrypts its backup with this password. If backup encryption is already on, enter the existing password twice. It is kept in your keychain. If it is lost, the backups cannot be opened by anyone."))
        guard let password else { return }
        Task { await model.setUpPhone(password: password) }
    }
}
