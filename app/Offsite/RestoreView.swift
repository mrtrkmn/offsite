import OffsiteKit
import SwiftUI

/// Choose what to bring back and where to put it.
struct RestoreView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.dismiss) private var dismiss
    let itemName: String

    @State private var versions: [Version] = []
    @State private var loading = true
    /// "google", or "<drive>/<version id>".
    @State private var choice = "google"
    @State private var destination: URL?

    private var item: Item? { model.status?.items.first { $0.name == itemName } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Restore “\(itemName)”").font(.headline)
            List(selection: $choice) {
                if model.status?.signedIn == true {
                    Label("Google Drive · current copy", systemImage: "cloud").tag("google")
                }
                ForEach(versions.reversed()) { version in
                    Label {
                        VStack(alignment: .leading) {
                            Text(Format.full(version.time))
                            Text("\(Format.files(version.files)) · \(Format.bytes(version.bytes)) · on \(version.drive)")
                                .font(.caption)
                                .foregroundStyle(.secondary)
                        }
                    } icon: {
                        Image(systemName: "externaldrive")
                    }
                    .tag("\(version.drive)/\(version.id)")
                }
            }
            .frame(height: 220)
            .overlay {
                if loading { ProgressView() }
            }
            HStack {
                Button("Choose Folder…") {
                    destination = Prompts.chooseFolder(prompt: String(localized: "Restore Here"), message: String(localized: "Choose an empty folder to restore into. Existing files with the same names are replaced."))
                }
                Text(destination?.path ?? String(localized: "No folder chosen")).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
            }
            if let activity = model.activity {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(activity).foregroundStyle(.secondary)
                }
            } else if let notice = model.notice {
                Text(notice.text).font(.callout).foregroundStyle(notice.isError ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
            }
            HStack {
                Spacer()
                Button("Close") { dismiss() }
                Button("Restore") { restore() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(destination == nil || item == nil || model.activity != nil)
            }
        }
        .padding(16)
        .frame(width: 440)
        .task {
            await model.refresh()
            if let item { versions = await model.versions(of: item) }
            if model.status?.signedIn != true, let newest = versions.last { choice = "\(newest.drive)/\(newest.id)" }
            loading = false
        }
    }

    private func restore() {
        guard let item, let destination else { return }
        let source: RestoreSource
        if choice == "google" {
            source = .google
        } else if let version = versions.first(where: { "\($0.drive)/\($0.id)" == choice }) {
            source = .drive(name: version.drive, version: version.id)
        } else {
            return
        }
        Task { await model.restore(item, to: destination, from: source) }
    }
}
