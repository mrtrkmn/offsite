import Foundation

/// When the app's own schedule should run again (App Store build).
public struct HourlySchedule: Sendable {
    public let every: TimeInterval

    public init(every: TimeInterval = 3600) {
        self.every = every
    }

    /// Due when it never ran, or when `every` has passed; a Mac that slept
    /// through several hours runs once, not once per missed hour.
    public func isDue(lastRun: Date?, now: Date) -> Bool {
        guard let lastRun else { return true }
        return now.timeIntervalSince(lastRun) >= every
    }
}

/// Who starts the automatic runs.
public enum ScheduleMode: @unchecked Sendable {
    /// launchd agents that the engine installs (Developer ID build).
    case launchd
    /// The app itself while it is open, with its choices kept in these defaults.
    case inApp(UserDefaults)
}
