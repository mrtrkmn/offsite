import OffsiteKit
@preconcurrency import UserNotifications

/// Tells the person, once, when something needs a look: a sync that failed,
/// or nothing having synced for a week.
@MainActor
final class Notifier {
    private var told: String?

    func consider(_ model: AppModel) {
        guard UserDefaults.standard.object(forKey: "notifyProblems") as? Bool ?? true else { return }
        let summary = model.summary
        guard summary.kind == .attention else {
            told = nil
            return
        }
        guard told != summary.text else { return }
        told = summary.text
        let body = summary.text
        UNUserNotificationCenter.current().requestAuthorization(options: [.alert]) { granted, _ in
            guard granted else { return }
            let content = UNMutableNotificationContent()
            content.title = "Offsite"
            content.body = body
            UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: "offsite.attention", content: content, trigger: nil))
        }
    }
}
