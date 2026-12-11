import OffsiteKit
import SwiftUI

/// The one model behind the menu bar icon, the panel and the windows.
#if APPSTORE
/// Sandboxed: the folders and drives the person chose are kept as bookmarks.
/// No launchd in the sandbox: the app runs the hourly backups itself.
@MainActor let appModel = AppModel(engine: .bundled(), bookmarks: Bookmarks(
    file: FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        .appendingPathComponent("Offsite/bookmarks.json")),
    schedule: .inApp(.standard))
#else
@MainActor let appModel = AppModel(engine: .bundled())
#endif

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

        Window("Find Backups", id: "find") {
            FindBackupsView().environmentObject(model)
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
    #if APPSTORE
    private let hourly = HourlySchedule()
    #endif

    func applicationDidFinishLaunching(_ notification: Notification) {
        if Snapshot.handle(CommandLine.arguments) {
            return
        }
        #if canImport(Sparkle)
        _ = Updates.shared
        #endif
        appModel.reopenBookmarks()
        // A drive that was not plugged in at launch can be opened once it is.
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didMountNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in
                appModel.reopenBookmarks()
                #if APPSTORE
                if appModel.isAutomatic { await appModel.runScheduled(mounted: true) }
                #endif
            }
        }
        #if APPSTORE
        // An hour slept through is made up once on waking.
        NSWorkspace.shared.notificationCenter.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { _ in
            Task { @MainActor in await self.runIfDue() }
        }
        #endif
        Task { await appModel.refresh() }
        // For checking the hover preview without a pointer: `--preview-file PATH`.
        if let at = CommandLine.arguments.firstIndex(of: "--preview-file"), CommandLine.arguments.count > at + 1 {
            FilePreview.shared.hover(URL(fileURLWithPath: CommandLine.arguments[at + 1]))
        }
        // The engine's own schedule does the syncing (the app's, in the App
        // Store build); this keeps the picture current.
        timer = Timer.scheduledTimer(withTimeInterval: 60, repeats: true) { _ in
            Task { @MainActor in
                #if APPSTORE
                await self.runIfDue()
                #endif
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

#if APPSTORE
extension AppDelegate {
    /// The hourly run, when automatic sync is on and an hour has passed.
    func runIfDue() async {
        guard appModel.isAutomatic, hourly.isDue(lastRun: appModel.lastScheduledRun, now: Date()) else { return }
        await appModel.runScheduled(mounted: false)
    }
}
#endif

/// Opens one of the app's windows from the menu bar panel and brings it forward.
@MainActor
func bringForward() {
    NSApp.activate(ignoringOtherApps: true)
}
