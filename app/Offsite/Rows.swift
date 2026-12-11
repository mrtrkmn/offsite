import OffsiteKit
import SwiftUI

/// The shape every line of the panel shares: a glyph, a title, a quieter
/// second line, and something at the trailing edge.
struct Row<Trailing: View>: View {
    let symbol: String
    let title: String
    var locked = false
    let detail: String
    var warn = false
    /// Gets told whether the pointer is over the row, to reveal its actions.
    @ViewBuilder var trailing: (Bool) -> Trailing
    @State private var hovering = false

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: symbol)
                .font(.system(size: 13))
                .frame(width: 26, height: 26)
                .background(.quaternary, in: Circle())
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 4) {
                    Text(title).font(.system(size: 13)).lineLimit(1)
                    if locked {
                        Image(systemName: "lock.fill")
                            .font(.system(size: 9))
                            .foregroundStyle(.secondary)
                            .help("Encrypted before upload")
                    }
                }
                Text(detail)
                    .font(.system(size: 11))
                    .foregroundStyle(warn ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(detail)
            }
            Spacer(minLength: 6)
            trailing(hovering)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background(Color.primary.opacity(hovering ? 0.07 : 0), in: RoundedRectangle(cornerRadius: 6))
        .padding(.horizontal, 6)
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
    }
}

/// A line that is just an action, like a menu item.
struct PlainRow: View {
    let symbol: String
    let title: String
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: symbol).font(.system(size: 12)).frame(width: 26)
                Text(title).font(.system(size: 13))
                Spacer()
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 5)
            .background(Color.primary.opacity(hovering ? 0.07 : 0), in: RoundedRectangle(cornerRadius: 6))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .padding(.horizontal, 6)
        .onHover { hovering = $0 }
    }
}

/// The "…" that appears on a row under the pointer and opens its actions.
struct MoreMenu<Items: View>: View {
    let visible: Bool
    @ViewBuilder var items: () -> Items

    var body: some View {
        Menu(content: items) {
            Image(systemName: "ellipsis.circle")
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .opacity(visible ? 1 : 0)
        .help("Actions")
    }
}

/// A thin bar for how full something is.
struct UsageBar: View {
    let fraction: Double

    var body: some View {
        Capsule()
            .fill(.quaternary)
            .frame(width: 54, height: 4)
            .overlay(alignment: .leading) {
                Capsule()
                    .fill(fraction > 0.9 ? AnyShapeStyle(.orange) : AnyShapeStyle(.tint))
                    .frame(width: max(4, 54 * min(1, fraction)), height: 4)
            }
    }
}

struct StateGlyph: View {
    enum Kind { case ok, problem, paused, waiting }
    let kind: Kind

    var body: some View {
        switch kind {
        case .ok: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
        case .problem: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
        case .paused: Image(systemName: "pause.circle.fill").foregroundStyle(.secondary)
        case .waiting: Image(systemName: "clock").foregroundStyle(.secondary)
        }
    }
}

struct GoogleRow: View {
    let status: Status
    let signIn: () -> Void

    var body: some View {
        Row(symbol: "cloud", title: "Google Drive", detail: detail, warn: (!status.signedIn && !status.remote.isEmpty) || status.signInNeeded) { _ in
            if status.signInNeeded {
                Button("Sign In…", action: signIn).controlSize(.small)
            } else if status.signedIn {
                if let used = status.drive?.used, let total = status.drive?.total, total > 0 {
                    UsageBar(fraction: Double(used) / Double(total))
                        .help("\(Format.bytes(used)) of \(Format.bytes(total)) used")
                }
            } else if status.remote.isEmpty {
                Button("Sign In…", action: signIn).controlSize(.small)
            } else {
                StateGlyph(kind: .waiting)
            }
        }
    }

    private var detail: String {
        if status.remote.isEmpty { return String(localized: "Not signed in") }
        if status.signInNeeded { return String(localized: "Sign in again") }
        guard status.signedIn else { return String(localized: "Waiting for a connection") }
        if let free = status.drive?.free {
            return String(localized: "Folder “\(status.driveFolder)” · \(Format.bytes(free)) free")
        }
        return String(localized: "Folder “\(status.driveFolder)”")
    }
}

struct DriveRow: View {
    let drive: Drive

    var body: some View {
        Row(symbol: "externaldrive", title: drive.name, detail: drive.statusLine(), warn: !drive.lastError.isEmpty) { _ in
            StateGlyph(kind: !drive.lastError.isEmpty ? .problem : drive.connected ? .ok : .waiting)
        }
    }

}

/// Which folders are opened up in the panel. Keys are "Item" or "Item/sub/folder".
@MainActor
final class PanelState: ObservableObject {
    @Published var open: Set<String> = []

    func toggle(_ key: String) {
        if open.contains(key) { open.remove(key) } else { open.insert(key) }
    }
}

struct ItemRow: View {
    @EnvironmentObject private var model: AppModel
    @EnvironmentObject private var panel: PanelState
    let item: Item
    let drives: [Drive]
    let restore: () -> Void

    private var problem: String? {
        if model.moved[item.name] != nil {
            // The row's title already names the item; the line has one line.
            return String(localized: "Moved or renamed. Choose again.")
        }
        if !item.lastError.isEmpty { return item.lastError }
        return item.drives.sorted { $0.key < $1.key }.first { !$0.value.lastError.isEmpty }.map { "\($0.key): \($0.value.lastError)" }
    }

    private var isFile: Bool {
        var isFolder: ObjCBool = true
        let exists = FileManager.default.fileExists(atPath: item.path, isDirectory: &isFolder)
        return exists && !isFolder.boolValue
    }

    private var symbol: String { isFile ? "doc" : "folder" }
    private var isOpen: Bool { panel.open.contains(item.name) }

    private var lastSync: Date? {
        ([item.lastSync] + item.drives.values.map(\.lastSync)).compactMap { Format.date($0) }.max()
    }

    /// This item's share of the running sync, if it is the one in flight.
    private var live: LiveProgress? {
        model.progress.flatMap { $0.item == item.name ? $0 : nil }
    }

    private var detail: String {
        if let live {
            let percent = live.fraction.map { " · \($0.formatted(.percent.precision(.fractionLength(0))))" } ?? ""
            return live.phase == "storing_on_drive" ? String(localized: "Storing on \(live.drive ?? String(localized: "drive"))\(percent)") : String(localized: "Backing up\(percent)")
        }
        if item.paused { return String(localized: "Paused") }
        if let problem { return problem }
        guard let lastSync else { return String(localized: "Not synced yet") }
        return "\(Format.files(item.files)) · \(Format.bytes(item.bytes)) · \(Format.ago(lastSync))"
    }

    var body: some View {
        Row(symbol: symbol, title: item.name, locked: item.locked,
            detail: detail, warn: problem != nil && !item.paused) { hovering in
            MoreMenu(visible: hovering) { actions }
            if !isFile {
                Image(systemName: "chevron.right")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(isOpen ? 90 : 0))
            }
            if let live {
                Group {
                    if let fraction = live.fraction {
                        ProgressView(value: fraction)
                    } else {
                        ProgressView()
                    }
                }
                .progressViewStyle(.circular)
                .controlSize(.mini)
                .frame(width: 16, height: 16)
            } else {
                StateGlyph(kind: item.paused ? .paused : problem != nil ? .problem : lastSync == nil ? .waiting : .ok)
            }
        }
        // A folder opens up to show what is in it; a file shows its preview
        // under a resting pointer and opens when clicked.
        .onTapGesture {
            if isFile {
                NSWorkspace.shared.open(URL(fileURLWithPath: item.path))
            } else {
                panel.toggle(item.name)
            }
        }
        .onHover { inside in
            if isFile { FilePreview.shared.hover(inside ? URL(fileURLWithPath: item.path) : nil) }
        }
        .help(isFile ? String(localized: "Click to open") : isOpen ? String(localized: "Click to close") : String(localized: "Click to see what is inside"))
        .contextMenu { actions }
        if isOpen && !isFile {
            FolderContents(item: item, folder: "", depth: 1)
        }
    }

    @ViewBuilder private var actions: some View {
        Button("Sync Now") { Task { await model.syncNow(item.name) } }
        Button(item.paused ? String(localized: "Resume") : String(localized: "Pause")) { Task { await model.setPaused(item, !item.paused) } }
        Divider()
        Button("Restore…", action: restore)
        Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: item.path)]) }
        #if APPSTORE
        Button("Choose Folder Again…") { Prompts.chooseAgain(item, model) }
        #endif
        Divider()
        Button("Stop Syncing…") { Prompts.confirmRemove(item, model) }
    }
}

struct PhoneRow: View {
    @EnvironmentObject private var model: AppModel
    let phone: Phone
    let setUp: () -> Void

    private var isSetUp: Bool { !phone.udid.isEmpty }

    var body: some View {
        Row(symbol: "iphone", title: "iPhone", detail: detail) { hovering in
            if !isSetUp {
                Button("Set Up…", action: setUp).controlSize(.small)
            } else {
                MoreMenu(visible: hovering) {
                    Button("Back Up Now") { Task { await model.backUpPhone() } }.disabled(!phone.connected)
                    Button("iPhone Settings…", action: setUp)
                }
                StateGlyph(kind: phone.lastBackup > 0 ? .ok : .waiting)
            }
        }
    }

    private var detail: String {
        guard isSetUp else { return phone.connected ? String(localized: "Connected · not set up") : String(localized: "Not set up") }
        let last = String(localized: "Last backup \(Format.ago(Format.date(seconds: phone.lastBackup)))")
        return phone.connected ? String(localized: "\(last) · connected") : last
    }
}

/// The backed-up contents of one folder of an item, one level; folders in it
/// open up the same way.
struct FolderContents: View {
    @EnvironmentObject private var model: AppModel
    @EnvironmentObject private var panel: PanelState
    let item: Item
    /// Path below the item, "" for its top level.
    let folder: String
    let depth: Int
    @State private var entries: [Entry]?

    /// More than this is a job for Finder.
    private static let limit = 40

    private func path(_ entry: Entry) -> String {
        folder.isEmpty ? entry.name : "\(folder)/\(entry.name)"
    }

    private func key(_ entry: Entry) -> String {
        "\(item.name)/\(path(entry))"
    }

    private var here: URL {
        URL(fileURLWithPath: item.path).appendingPathComponent(folder)
    }

    var body: some View {
        VStack(spacing: 0) {
            if let entries {
                ForEach(entries.prefix(Self.limit)) { entry in
                    EntryRow(entry: entry, depth: depth, open: panel.open.contains(key(entry))) {
                        if entry.folder {
                            panel.toggle(key(entry))
                        } else {
                            NSWorkspace.shared.open(entry.url)
                        }
                    }
                    if entry.folder && panel.open.contains(key(entry)) {
                        AnyView(FolderContents(item: item, folder: path(entry), depth: depth + 1))
                    }
                }
                if entries.isEmpty {
                    note(String(localized: "Nothing is backed up from here"))
                } else if entries.count > Self.limit {
                    Button {
                        NSWorkspace.shared.open(here)
                    } label: {
                        note(String(localized: "\(entries.count - Self.limit) more… Show in Finder"))
                    }
                    .buttonStyle(.plain)
                }
            } else {
                note(String(localized: "Loading…"))
            }
        }
        .task(id: item.lastSync) { entries = await model.files(of: item, in: folder) }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(.system(size: 11))
            .foregroundStyle(.secondary)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.leading, EntryRow.indent(depth) + 22)
            .padding(.vertical, 3)
    }
}

/// One file or folder inside an item.
struct EntryRow: View {
    let entry: Entry
    let depth: Int
    let open: Bool
    let action: () -> Void
    @State private var hovering = false

    static func indent(_ depth: Int) -> CGFloat {
        30 + CGFloat(depth - 1) * 14
    }

    var body: some View {
        HStack(spacing: 6) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: entry.path))
                .resizable()
                .frame(width: 16, height: 16)
            Text(entry.name)
                .font(.system(size: 12))
                .lineLimit(1)
                .truncationMode(.middle)
            Spacer(minLength: 6)
            if entry.folder {
                Image(systemName: "chevron.right")
                    .font(.system(size: 8, weight: .semibold))
                    .foregroundStyle(.tertiary)
                    .rotationEffect(.degrees(open ? 90 : 0))
            } else {
                Text(Format.bytes(entry.size))
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
            }
        }
        .padding(.leading, Self.indent(depth))
        .padding(.trailing, 10)
        .padding(.vertical, 3)
        .background(Color.primary.opacity(hovering ? 0.07 : 0), in: RoundedRectangle(cornerRadius: 5))
        .padding(.horizontal, 6)
        .contentShape(Rectangle())
        .onTapGesture(perform: action)
        .onHover { inside in
            hovering = inside
            if !entry.folder { FilePreview.shared.hover(inside ? entry.url : nil) }
        }
        .contextMenu {
            Button("Open") { NSWorkspace.shared.open(entry.url) }
            Button("Show in Finder") { NSWorkspace.shared.activateFileViewerSelecting([entry.url]) }
        }
    }
}
