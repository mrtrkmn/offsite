#if canImport(Sparkle)
import Combine
import Sparkle
@preconcurrency import UserNotifications

/// Updates through Sparkle, for the copy of Offsite downloaded from GitHub.
/// The App Store copy has no Sparkle; the App Store updates it.
///
/// Offsite lives in the menu bar, so an update window that opens while the
/// person works in another app is easy to miss. Sparkle shows it itself only
/// when it can bring it to the front; otherwise Offsite posts a notification
/// and the panel's update row names the new version ("gentle reminders").
@MainActor
final class Updates: NSObject, ObservableObject {
    static let shared = Updates()

    /// Debug builds never look for updates: every release would look newer than them.
    #if DEBUG
    static let isActive = false
    #else
    static let isActive = true
    #endif

    @Published private(set) var canCheck = false
    @Published var automaticallyChecks = false {
        didSet { controller?.updater.automaticallyChecksForUpdates = automaticallyChecks }
    }
    /// The version found by a scheduled check that the person has not looked at yet.
    @Published private(set) var waiting: String?

    private var controller: SPUStandardUpdaterController?
    private static let reminder = "offsite.update"

    private override init() {
        super.init()
        let controller = SPUStandardUpdaterController(startingUpdater: Self.isActive, updaterDelegate: nil, userDriverDelegate: self)
        self.controller = controller
        automaticallyChecks = controller.updater.automaticallyChecksForUpdates
        controller.updater.publisher(for: \.canCheckForUpdates).assign(to: &$canCheck)
    }

    /// Looks for an update, or brings one that is waiting to the front.
    func check() {
        controller?.checkForUpdates(nil)
    }

    private func remind(of version: String) {
        waiting = version
        let body = String(localized: "Offsite \(version) is ready. Open the Offsite menu to update.")
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) { granted, _ in
            guard granted else { return }
            let content = UNMutableNotificationContent()
            content.title = "Offsite"
            content.body = body
            UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: Self.reminder, content: content, trigger: nil))
        }
    }

    private func forget() {
        waiting = nil
        UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [Self.reminder])
    }
}

extension Updates: SPUStandardUserDriverDelegate {
    nonisolated var supportsGentleScheduledUpdateReminders: Bool { true }

    nonisolated func standardUserDriverShouldHandleShowingScheduledUpdate(_ update: SUAppcastItem, andInImmediateFocus immediateFocus: Bool) -> Bool {
        immediateFocus
    }

    nonisolated func standardUserDriverWillHandleShowingUpdate(_ handleShowingUpdate: Bool, forUpdate update: SUAppcastItem, state: SPUUserUpdateState) {
        let version = update.displayVersionString
        MainActor.assumeIsolated {
            if !handleShowingUpdate { remind(of: version) }
        }
    }

    nonisolated func standardUserDriverDidReceiveUserAttention(forUpdate update: SUAppcastItem) {
        MainActor.assumeIsolated { forget() }
    }

    nonisolated func standardUserDriverWillFinishUpdateSession() {
        MainActor.assumeIsolated { forget() }
    }
}
#endif
