import OffsiteKit
import SwiftUI

/// Draws the panel or a window into a picture file, for looking at the design
/// without clicking through the app.
@MainActor
enum Snapshot {
    /// `--render-panel FILE [--open KEYS]`, `--render-preview FILE PATH`, `--render-settings FILE [--tab N]`,
    /// `--render-restore FILE ITEM`, `--render-find FILE`; add `--dark` for dark mode
    /// and `--scale N` for N pixels per point (store pictures use 3).
    static func handle(_ arguments: [String]) -> Bool {
        func value(after flag: String, offset: Int = 1) -> String? {
            guard let at = arguments.firstIndex(of: flag), arguments.count > at + offset else { return nil }
            return arguments[at + offset]
        }
        let dark = arguments.contains("--dark")
        scale = max(1, Int(value(after: "--scale") ?? "1") ?? 1)
        if let path = value(after: "--render-panel") {
            // --open "Item,Item/sub": folders to show opened up.
            let open = Set((value(after: "--open") ?? "").split(separator: ",").map(String.init))
            let view = PanelView(initiallyOpen: open).background(Color(nsColor: .windowBackgroundColor)).clipShape(RoundedRectangle(cornerRadius: 12))
            render(view, to: path, dark: dark)
        } else if let path = value(after: "--render-preview"), let file = value(after: "--render-preview", offset: 2) {
            render(PreviewCard(url: URL(fileURLWithPath: file)).padding(16).background(Color(nsColor: .windowBackgroundColor)), to: path, dark: dark)
        } else if let path = value(after: "--render-settings") {
            let tab = Int(value(after: "--tab") ?? "0") ?? 0
            render(SettingsView(tab: tab).background(Color(nsColor: .windowBackgroundColor)), to: path, dark: dark)
        } else if let path = value(after: "--render-find") {
            render(FindBackupsView().background(Color(nsColor: .windowBackgroundColor)).clipShape(RoundedRectangle(cornerRadius: 12)), to: path, dark: dark)
        } else if let path = value(after: "--render-restore"), let item = value(after: "--render-restore", offset: 2) {
            render(RestoreView(itemName: item).background(Color(nsColor: .windowBackgroundColor)).clipShape(RoundedRectangle(cornerRadius: 12)), to: path, dark: dark)
        } else {
            return false
        }
        return true
    }

    private static var scale = 1

    private static func render(_ view: some View, to path: String, dark: Bool) {
        Task {
            appModel.reopenBookmarks()
            await appModel.refresh()
            let host = NSHostingView(rootView: view.environmentObject(appModel))
            let window = NSWindow(contentRect: NSRect(x: -4000, y: -4000, width: 400, height: 600), styleMask: [.borderless], backing: .buffered, defer: false)
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.backgroundColor = .clear
            window.contentView = host
            window.orderFrontRegardless()
            // Give SwiftUI a moment to lay out and load what it shows.
            try? await Task.sleep(nanoseconds: 1_500_000_000)
            host.frame = NSRect(origin: .zero, size: host.fittingSize)
            window.setContentSize(host.fittingSize)
            host.layoutSubtreeIfNeeded()
            try? await Task.sleep(nanoseconds: 400_000_000)
            let size = host.bounds.size
            if let image = NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: Int(size.width) * scale, pixelsHigh: Int(size.height) * scale,
                bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) {
                image.size = size
                host.cacheDisplay(in: host.bounds, to: image)
                try? image.representation(using: .png, properties: [:])?.write(to: URL(fileURLWithPath: path))
            }
            NSApp.terminate(nil)
        }
    }
}
