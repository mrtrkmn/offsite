import OffsiteKit
import SwiftUI

/// The one model behind the menu bar icon, the panel and the windows.
@MainActor let appModel = AppModel(engine: .bundled())

@main
struct OffsiteApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @ObservedObject private var model = appModel

    var body: some Scene {
        MenuBarExtra {
            PanelView().environmentObject(model)
        } label: {
            MenuBarLabel(model: model)
        }
        .menuBarExtraStyle(.window)

        Settings {
            SettingsView().environmentObject(model)
        }

        WindowGroup("Restore", id: "restore", for: String.self) { name in
            RestoreView(itemName: name.wrappedValue ?? "").environmentObject(model)
        }
        .windowResizability(.contentSize)
    }
}

enum MenuBarIcon {
    static func symbol(for kind: Summary.Kind) -> String {
        switch kind {
        case .ok: "checkmark.icloud"
        case .working: "arrow.clockwise.icloud"
        case .attention: "exclamationmark.icloud"
        case .setup: "icloud"
        }
    }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate {
    private var timer: Timer?
    private var watcher: Timer?
    private let notifier = Notifier()

    func applicationDidFinishLaunching(_ notification: Notification) {
        if Snapshot.handle(CommandLine.arguments) {
            return
        }
        #if canImport(Sparkle)
        _ = Updates.shared
        #endif
        Task { await appModel.refresh() }
        // For checking the hover preview without a pointer: `--preview-file PATH`.
        if let at = CommandLine.arguments.firstIndex(of: "--preview-file"), CommandLine.arguments.count > at + 1 {
            FilePreview.shared.hover(URL(fileURLWithPath: CommandLine.arguments[at + 1]))
        }
        // The engine's own schedule does the syncing; this only keeps the picture current.
        timer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { _ in
            Task { @MainActor in
                await appModel.refresh()
                self.notifier.consider(appModel)
            }
        }
        // While a sync runs and the panel is closed, keep the icon's progress
        // current; idle, this does nothing (the panel polls every second itself).
        watcher = Timer.scheduledTimer(withTimeInterval: 10, repeats: true) { _ in
            Task { @MainActor in
                if appModel.shouldWatch { await appModel.pollProgress() }
            }
        }
    }
}

/// Opens one of the app's windows from the menu bar panel and brings it forward.
@MainActor
func bringForward() {
    NSApp.activate(ignoringOtherApps: true)
}
