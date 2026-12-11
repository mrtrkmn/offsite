import OffsiteKit
import QuickLookThumbnailing
import SwiftUI

/// The preview that appears beside the panel while the pointer rests on a
/// file. It never takes the keyboard or the mouse, so the panel stays open
/// and the file under the pointer can still be clicked to open it.
@MainActor
final class FilePreview {
    static let shared = FilePreview()
    private var window: NSPanel?
    private var pending: Task<Void, Never>?

    /// Call with a file when the pointer enters its row, with nil when it leaves.
    func hover(_ url: URL?) {
        pending?.cancel()
        guard let url else {
            window?.orderOut(nil)
            return
        }
        pending = Task {
            // Only for a pointer that rests, not one passing over.
            try? await Task.sleep(nanoseconds: 400_000_000)
            guard !Task.isCancelled else { return }
            show(url)
        }
    }

    func hide() {
        hover(nil)
    }

    private func show(_ url: URL) {
        let window = self.window ?? makeWindow()
        self.window = window
        let card = NSHostingView(rootView: PreviewCard(url: url))
        window.contentView = card
        let size = card.fittingSize
        let pointer = NSEvent.mouseLocation
        let screen = NSScreen.screens.first { $0.frame.contains(pointer) } ?? NSScreen.main
        let visible = screen?.visibleFrame ?? NSRect(x: 0, y: 0, width: 1440, height: 900)
        // Beside the window the pointer is in: left of it if there is room, else right.
        let anchor = NSApp.windows.first { $0.isVisible && $0 !== window && $0.frame.contains(pointer) }?.frame
            ?? NSRect(origin: pointer, size: .zero)
        var x = anchor.minX - size.width - 8
        if x < visible.minX + 8 { x = anchor.maxX + 8 }
        let y = min(max(pointer.y - size.height / 2, visible.minY + 8), visible.maxY - size.height - 8)
        window.setFrame(NSRect(x: x, y: y, width: size.width, height: size.height), display: true)
        window.orderFrontRegardless()
    }

    private func makeWindow() -> NSPanel {
        let panel = NSPanel(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: true)
        panel.isFloatingPanel = true
        panel.level = .popUpMenu
        panel.backgroundColor = .clear
        panel.isOpaque = false
        panel.hasShadow = true
        panel.ignoresMouseEvents = true
        panel.hidesOnDeactivate = false
        panel.collectionBehavior = [.transient, .ignoresCycle, .fullScreenAuxiliary]
        return panel
    }
}

/// What the preview shows: the file's contents as Quick Look draws them, and
/// a line about the file.
struct PreviewCard: View {
    let url: URL
    @State private var picture: NSImage?

    private static let box = CGSize(width: 300, height: 240)

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ZStack {
                if let picture {
                    Image(nsImage: picture)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: 6))
                        .shadow(color: .black.opacity(0.15), radius: 3, y: 1)
                } else {
                    Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .frame(width: 96, height: 96)
                }
            }
            .frame(width: Self.box.width, height: Self.box.height)
            VStack(alignment: .leading, spacing: 2) {
                Text(url.lastPathComponent)
                    .font(.system(size: 13, weight: .semibold))
                    .lineLimit(2)
                    .truncationMode(.middle)
                Text(Self.facts(url))
                    .font(.system(size: 11))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                Text("Click the file to open it")
                    .font(.system(size: 11))
                    .foregroundStyle(.tertiary)
            }
            .frame(width: Self.box.width, alignment: .leading)
        }
        .padding(12)
        .background(.regularMaterial, in: RoundedRectangle(cornerRadius: 12))
        .overlay(RoundedRectangle(cornerRadius: 12).strokeBorder(.separator, lineWidth: 0.5))
        .task(id: url) { picture = await Self.picture(of: url) }
    }

    /// "PDF document · 1.2 MB · changed yesterday"
    static func facts(_ url: URL) -> String {
        let values = try? url.resourceValues(forKeys: [.localizedTypeDescriptionKey, .fileSizeKey, .contentModificationDateKey])
        var parts: [String] = []
        if let kind = values?.localizedTypeDescription { parts.append(kind) }
        if let size = values?.fileSize { parts.append(Format.bytes(Int64(size))) }
        if let changed = values?.contentModificationDate { parts.append(String(localized: "changed \(Format.ago(changed))")) }
        return parts.joined(separator: " · ")
    }

    /// The file's contents as a picture, the way Finder's preview draws them.
    static func picture(of url: URL) async -> NSImage? {
        let scale = NSScreen.main?.backingScaleFactor ?? 2
        let request = QLThumbnailGenerator.Request(fileAt: url, size: box, scale: scale, representationTypes: .thumbnail)
        return try? await QLThumbnailGenerator.shared.generateBestRepresentation(for: request).nsImage
    }
}
