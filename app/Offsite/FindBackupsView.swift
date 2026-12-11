import OffsiteKit
import SwiftUI

/// The backups on Google Drive and the plugged-in drives, including ones not
/// set up on this Mac (a new Mac, or a folder that was stopped), to restore.
struct FindBackupsView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    @State private var found: Discovered?
    @State private var looking = true

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section("Google Drive") {
                    if looking {
                        ProgressView().frame(maxWidth: .infinity)
                    } else if let google = found?.googleDrive {
                        if google.isEmpty {
                            Text("No backups on Google Drive.").foregroundStyle(.secondary)
                        }
                        ForEach(google) { item in
                            FoundRow(name: item.name, locked: item.locked, detail: item.locked ? nil : earlier(item.versions.count)) {
                                restore(item.name, from: nil)
                            }
                        }
                    } else {
                        Text("Google Drive cannot be reached or you are not signed in.").foregroundStyle(.secondary)
                    }
                }
                ForEach((found?.drives ?? []).filter { !$0.items.isEmpty }, id: \.drive) { drive in
                    Section(drive.drive) {
                        ForEach(drive.items, id: \.name) { series in
                            FoundRow(name: series.name, locked: false, detail: versions(series)) {
                                restore(series.name, from: drive.drive)
                            }
                        }
                    }
                }
            }
            .formStyle(.grouped)
            HStack(spacing: 6) {
                if let activity = model.activity {
                    ProgressView().controlSize(.small)
                    Text(activity).foregroundStyle(.secondary)
                } else if let notice = model.notice {
                    Text(notice.text).font(.callout).foregroundStyle(notice.isError ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                        .lineLimit(2)
                }
                Spacer()
                Button("Close") { dismiss() }
            }
            .padding([.horizontal, .bottom], 20)
        }
        .frame(width: 460, height: 440)
        .task {
            found = await model.discover()
            looking = false
        }
    }

    private func earlier(_ count: Int) -> String? {
        switch count {
        case 0: nil
        case 1: String(localized: "1 earlier version")
        default: String(localized: "\(count) earlier versions")
        }
    }

    private func versions(_ series: FoundSeries) -> String {
        series.snapshots == 1
            ? String(localized: "1 version, latest \(Format.ago(series.latest))")
            : String(localized: "\(series.snapshots) versions, latest \(Format.ago(series.latest))")
    }

    /// Restore into an empty folder the person chooses, then offer to keep
    /// backing it up under the same name. A locked backup on Google Drive needs
    /// its password for both; when Google Drive could not say, the person
    /// chooses, so a folder that was locked is not uploaded unencrypted.
    private func restore(_ name: String, from drive: String?) {
        guard let destination = Prompts.chooseFolder(
            prompt: String(localized: "Restore Here"),
            message: String(localized: "Choose an empty folder to restore into. Existing files with the same names are replaced.")) else { return }
        let copy = found?.googleCopy(of: name) ?? .unknown
        let setUpHere = model.status?.items.contains { $0.name.caseInsensitiveCompare(name) == .orderedSame } == true
        let askPassword = {
            Prompts.existingPassword(
                title: String(localized: "Password for “\(name)”"),
                message: String(localized: "Enter the password its backups are protected with."))
        }
        var given: String?
        if copy == .locked && drive == nil && !setUpHere {
            guard let password = askPassword() else { return }
            given = password
        }
        let password = given
        Task {
            let restored: Bool
            if let drive {
                restored = await model.restoreFromDrive(name, drive: drive, to: destination)
            } else {
                restored = await model.restoreFound(name, to: destination, password: password)
            }
            // Already set up on this Mac: the restore was only a copy.
            guard restored, !setUpHere else { return }
            var keep = password
            switch copy {
            case .locked:
                guard Prompts.keepBackingUp(name, lock: nil) != nil else { return }
                if keep == nil {
                    // The engine checks it against the backup on Google Drive.
                    guard let asked = askPassword() else { return }
                    keep = asked
                }
            case .unlocked:
                guard Prompts.keepBackingUp(name, lock: nil) != nil else { return }
            case .none, .unknown:
                guard let lock = Prompts.keepBackingUp(name, lock: copy == .unknown) else { return }
                if lock {
                    guard let chosen = Prompts.newPassword(
                        title: String(localized: "Password for “\(name)”"),
                        message: String(localized: "If it was protected with a password before, use the same one. The files are encrypted with it before they are uploaded.")) else { return }
                    keep = chosen
                }
            }
            guard await model.continueBackingUp(destination, name: name, password: keep) != nil else { return }
            #if APPSTORE
            Prompts.askToOpenAtLogin()
            #endif
        }
    }
}

private struct FoundRow: View {
    let name: String
    let locked: Bool
    let detail: String?
    let restore: () -> Void

    var body: some View {
        HStack {
            Image(systemName: "folder").foregroundStyle(.secondary)
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 4) {
                    Text(name)
                    if locked {
                        Image(systemName: "lock.fill").font(.caption).foregroundStyle(.secondary)
                            .help("Encrypted before upload")
                    }
                }
                if let detail {
                    Text(detail).font(.caption).foregroundStyle(.secondary)
                }
            }
            Spacer()
            Button("Restore…", action: restore)
        }
    }
}
