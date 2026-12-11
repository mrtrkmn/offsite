import OffsiteKit
import SwiftUI

/// The panel under the menu bar icon.
struct PanelView: View {
    @EnvironmentObject private var model: AppModel
    @Environment(\.openWindow) private var openWindow
    @Environment(\.openSettings) private var openSettings
    @StateObject private var state = PanelState()
    /// Folders to show opened up from the start (used when drawing pictures of the panel).
    var initiallyOpen: Set<String> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            if let progress = model.progress {
                ProgressCard(progress: progress)
            }
            if let notice = model.notice {
                NoticeBar(notice: notice) { model.notice = nil }
            }
            if let status = model.status {
                rule
                SectionTitle(String(localized: "Destinations"))
                GoogleRow(status: status) { settings() }
                ForEach(status.drives) { DriveRow(drive: $0) }
                if status.drives.isEmpty {
                    PlainRow(symbol: "externaldrive.badge.plus", title: String(localized: "Add an external drive…")) { settings() }
                }
                rule
                SectionTitle(String(localized: "Backed up"))
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(status.items) { item in
                            ItemRow(item: item, drives: status.drives) { openWindow(id: "restore", value: item.name); bringForward() }
                        }
                        // Nothing set up here yet: perhaps a new Mac with backups waiting.
                        if status.items.isEmpty {
                            PlainRow(symbol: "magnifyingglass", title: String(localized: "Find Existing Backups…")) {
                                openWindow(id: "find")
                                bringForward()
                            }
                        }
                        #if !APPSTORE
                        PhoneRow(phone: status.phone) { settings() }
                        #endif
                    }
                }
                .frame(maxHeight: 360)
                .fixedSize(horizontal: false, vertical: true)
            }
            rule
            PlainRow(symbol: "plus", title: String(localized: "Add Folder or File…")) { Prompts.addFolder(model) }
            PlainRow(symbol: "line.3.horizontal.decrease", title: String(localized: "Ignore Rules…")) { Prompts.openIgnoreRules(model) }
            #if canImport(Sparkle)
            if Updates.isActive {
                UpdateRow(updates: Updates.shared)
            }
            #endif
            PlainRow(symbol: "gearshape", title: String(localized: "Settings…")) { settings() }
            PlainRow(symbol: "power", title: String(localized: "Quit Offsite")) { NSApp.terminate(nil) }
                .padding(.bottom, 6)
        }
        .frame(width: 340)
        .environmentObject(state)
        .task {
            await model.refresh()
            // Live numbers while the panel is open; the file read is cheap.
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                await model.pollProgress()
            }
        }
        .onAppear { state.open.formUnion(initiallyOpen) }
        .onDisappear { FilePreview.shared.hide() }
    }

    private var rule: some View {
        Divider().padding(.horizontal, 14).padding(.vertical, 5)
    }

    private func settings() {
        openSettings()
        bringForward()
    }

    private var header: some View {
        HStack(spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Offsite").font(.system(size: 13, weight: .semibold))
                Text(model.summary.text)
                    .font(.system(size: 11))
                    .foregroundStyle(model.summary.kind == .attention ? AnyShapeStyle(.orange) : AnyShapeStyle(.secondary))
            }
            Spacer()
            if model.syncing || model.activity != nil || model.progress != nil {
                ProgressView().controlSize(.small)
            } else {
                Button {
                    Task { await model.syncNow() }
                } label: {
                    Label("Sync Now", systemImage: "arrow.triangle.2.circlepath")
                        .font(.system(size: 12))
                }
                .buttonStyle(.bordered)
                .controlSize(.small)
                .disabled(model.status?.items.isEmpty ?? true)
            }
        }
        .padding(.horizontal, 14)
        .padding(.top, 12)
        .padding(.bottom, 8)
    }
}

struct SectionTitle: View {
    let text: String
    init(_ text: String) { self.text = text }
    var body: some View {
        Text(text)
            .font(.system(size: 11, weight: .semibold))
            .foregroundStyle(.secondary)
            .padding(.horizontal, 14)
            .padding(.bottom, 3)
    }
}

/// What just happened or went wrong, until dismissed.
struct NoticeBar: View {
    let notice: Notice
    let dismiss: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: notice.isError ? "exclamationmark.triangle.fill" : "info.circle.fill")
                .foregroundStyle(notice.isError ? .orange : .secondary)
            Text(notice.text)
                .font(.system(size: 11))
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
            Spacer(minLength: 0)
            Button(action: dismiss) { Image(systemName: "xmark") }
                .buttonStyle(.plain)
                .foregroundStyle(.secondary)
                .help("Dismiss")
        }
        .font(.system(size: 11))
        .padding(8)
        .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 8))
        .padding(.horizontal, 12)
        .padding(.bottom, 4)
    }
}

#if canImport(Sparkle)
/// "Check for Updates…", or the new version's name once a scheduled check found one.
private struct UpdateRow: View {
    @ObservedObject var updates: Updates

    var body: some View {
        if let version = updates.waiting {
            PlainRow(symbol: "arrow.down.circle.fill", title: String(localized: "Update to \(version)…")) { updates.check() }
        } else {
            PlainRow(symbol: "arrow.down.circle", title: String(localized: "Check for Updates…")) { updates.check() }
        }
    }
}
#endif
