import OffsiteKit
import ServiceManagement
import SwiftUI

struct SettingsView: View {
    @EnvironmentObject private var model: AppModel
    @State var tab = 0

    var body: some View {
        TabView(selection: $tab) {
            GeneralSettings().tabItem { Label("General", systemImage: "gearshape") }.tag(0)
            DriveSettings().tabItem { Label("Drives", systemImage: "externaldrive") }.tag(1)
            #if !APPSTORE
            PhoneSettings().tabItem { Label("iPhone", systemImage: "iphone") }.tag(2)
            #endif
        }
        .frame(width: 460)
        .task { await model.refresh() }
    }
}

/// The line of words under a settings page that says what is going on.
private struct ActivityLine: View {
    @EnvironmentObject private var model: AppModel

    var body: some View {
        if let activity = model.activity {
            HStack(spacing: 6) {
                ProgressView().controlSize(.small)
                Text(activity)
            }
            .font(.callout)
            .foregroundStyle(.secondary)
        } else if let notice = model.notice {
            Label(notice.text, systemImage: notice.isError ? "exclamationmark.triangle.fill" : "checkmark.circle")
                .font(.callout)
                .foregroundStyle(notice.isError ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                .textSelection(.enabled)
        }
    }
}

private struct GeneralSettings: View {
    /// No usable sign-in yet, or Google stopped accepting it.
    private var needsSignIn: Bool {
        model.status?.remote.isEmpty != false || model.status?.signInNeeded == true
    }

    private var signInNote: String {
        #if APPSTORE
        if !GoogleSignInFlow.shared.isAvailable {
            return String(localized: "Google sign-in is not set up in this build.")
        }
        return String(localized: "Sign-in opens in a Google window. Offsite can only see the files it creates itself.")
        #else
        String(localized: "Sign-in opens in your browser. Offsite can only see the files it creates itself.")
        #endif
    }

    @EnvironmentObject private var model: AppModel
    @Environment(\.openWindow) private var openWindow
    @State private var folder = ""
    @State private var openAtLogin = SMAppService.mainApp.status == .enabled
    @AppStorage("notifyProblems") private var notifyProblems = true

    var body: some View {
        Form {
            Section("Google Drive") {
                LabeledContent("Account") {
                    Text(model.status?.signInNeeded == true ? String(localized: "Sign in again") : model.status?.signedIn == true ? String(localized: "Signed in") : model.status?.remote.isEmpty == false ? String(localized: "Signed in, not reachable right now") : String(localized: "Not signed in"))
                        .foregroundStyle(.secondary)
                }
                TextField("Drive folder", text: $folder, prompt: Text(verbatim: Build.driveFolder))
                    .help("Everything is kept inside this folder on your Google Drive.")
                Button(needsSignIn ? String(localized: "Sign In with Google…") : String(localized: "Use This Folder")) {
                    let chosen = folder.isEmpty ? Build.driveFolder : folder
                    #if APPSTORE
                    if needsSignIn {
                        GoogleSignInFlow.shared.start(model, folder: chosen)
                        return
                    }
                    #endif
                    Task { await model.signIn(folder: chosen) }
                }
                .disabled(model.activity != nil || (Build.appStore && needsSignIn && !GoogleSignInFlow.shared.isAvailable))
                Text(signInNote)
                    .font(.caption)
                    .foregroundStyle(.secondary)
            }
            Section {
                Button("Find Backups…") {
                    openWindow(id: "find")
                    bringForward()
                }
            }
            Section("Automatic") {
                Toggle("Sync every hour, and when a drive is plugged in", isOn: Binding(
                    get: { model.isAutomatic },
                    set: { on in Task { await model.setAutomatic(on) } }))
                Toggle("Open Offsite at login", isOn: $openAtLogin)
                    .onChange(of: openAtLogin) { _, on in
                        do {
                            if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
                        } catch {
                            model.notice = Notice(text: String(localized: "Could not change the login item: \(error.localizedDescription)"), isError: true)
                            openAtLogin = SMAppService.mainApp.status == .enabled
                        }
                    }
                Toggle("Notify me when a sync fails or nothing has synced for a week", isOn: $notifyProblems)
            }
            #if canImport(Sparkle)
            if Updates.isActive {
                UpdateSettings()
            }
            #endif
            ActivityLine()
        }
        .formStyle(.grouped)
        .onAppear { folder = model.status?.driveFolder ?? "" }
        .onChange(of: model.status?.driveFolder) { _, new in if folder.isEmpty { folder = new ?? "" } }
    }
}

#if canImport(Sparkle)
private struct UpdateSettings: View {
    @ObservedObject private var updates = Updates.shared

    var body: some View {
        Section {
            Toggle("Check for updates every day", isOn: $updates.automaticallyChecks)
            Button("Check Now") { updates.check() }
                .disabled(!updates.canCheck)
            Text("Offsite asks before it installs an update.")
                .font(.caption)
                .foregroundStyle(.secondary)
        } header: {
            Text("Updates")
        }
    }
}
#endif

private struct DriveSettings: View {
    @EnvironmentObject private var model: AppModel

    var body: some View {
        Form {
            Section {
                if model.status?.drives.isEmpty ?? true {
                    Text("No external drive is set up yet.").foregroundStyle(.secondary)
                }
                ForEach(model.status?.drives ?? []) { drive in
                    HStack {
                        Image(systemName: "externaldrive")
                        VStack(alignment: .leading) {
                            Text(drive.name)
                            Text(drive.statusLine(showingCheck: true)).font(.caption).foregroundStyle(drive.lastError.isEmpty ? AnyShapeStyle(.secondary) : AnyShapeStyle(.orange))
                        }
                        Spacer()
                        Button("Check") { Task { await model.checkDrive(drive.name) } }.disabled(!drive.connected || model.activity != nil)
                        Button("Remove") { Task { await model.removeDrive(drive.name) } }.disabled(model.activity != nil)
                    }
                }
                Button("Add Drive…") { Prompts.addDrive(model) }.disabled(model.activity != nil)
            } header: {
                Text("External drives")
            } footer: {
                Text("Each drive holds an encrypted backup with earlier versions: hourly for a day, daily for a month, monthly for a year. A drive is backed up to whenever it is plugged in. Removing a drive here leaves its backups on the drive.")
            }
            ActivityLine()
        }
        .formStyle(.grouped)
    }

}

private struct PhoneSettings: View {
    @EnvironmentObject private var model: AppModel

    var body: some View {
        Form {
            Section {
                LabeledContent("iPhone") {
                    Text(model.status?.phone.connected == true ? String(localized: "Connected") : String(localized: "Not connected")).foregroundStyle(.secondary)
                }
                LabeledContent("Last backup") {
                    Text(Format.ago(Format.date(seconds: model.status?.phone.lastBackup ?? 0))).foregroundStyle(.secondary)
                }
                HStack {
                    Button(model.status?.phone.udid.isEmpty ?? true ? String(localized: "Set Up…") : String(localized: "Change Password Entry…")) { Prompts.setUpPhone(model) }
                        .disabled(model.status?.phone.connected != true || model.activity != nil)
                    Button("Back Up Now") { Task { await model.backUpPhone() } }
                        .disabled(model.status?.phone.connected != true || model.status?.phone.udid.isEmpty ?? true || model.activity != nil)
                }
            } header: {
                Text("iPhone backup")
            } footer: {
                Text("Connect the iPhone by cable, unlock it and tap Trust. The iPhone encrypts the backup itself before it reaches the Mac; WhatsApp chats and media are part of it. A full backup needs as much free space as the phone uses.")
            }
            ActivityLine()
        }
        .formStyle(.grouped)
    }
}
