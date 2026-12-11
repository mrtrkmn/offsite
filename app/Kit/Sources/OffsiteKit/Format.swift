import Foundation

/// Words and numbers as they appear on the panel.
public enum Format {
    public static func bytes(_ count: Int64) -> String {
        ByteCountFormatter.string(fromByteCount: count, countStyle: .file)
    }

    /// "1 file", "177,676 files".
    public static func files(_ count: Int64) -> String {
        let text = number(count)
        return count == 1 ? String(localized: "\(text) file") : String(localized: "\(text) files")
    }

    /// 177676 -> "177,676" in the person's own way of writing numbers.
    public static func number(_ value: Int64) -> String {
        value.formatted(.number)
    }

    /// "1.2 MB/s".
    public static func rate(bytesPerSecond: Double) -> String {
        String(localized: "\(bytes(Int64(bytesPerSecond.rounded())))/s")
    }

    /// "210 files/min"; rounded so it does not flicker.
    public static func rate(filesPerMinute: Double) -> String {
        let rounded = filesPerMinute >= 100 ? (filesPerMinute / 10).rounded() * 10 : filesPerMinute.rounded()
        return String(localized: "\(number(Int64(rounded))) files/min")
    }

    /// Time left, rounded for people: "less than a minute", "about 25 minutes",
    /// "about 11 hours", "about 3 days". Never seconds.
    public static func timeLeft(seconds: Double) -> String {
        if seconds < 60 { return String(localized: "less than a minute") }
        let formatter = DateComponentsFormatter()
        formatter.unitsStyle = .full
        formatter.maximumUnitCount = 1
        let value: TimeInterval
        if seconds < 90 * 60 {
            formatter.allowedUnits = [.minute]
            value = max(60, (seconds / 60).rounded() * 60)
        } else if seconds < 48 * 3600 {
            formatter.allowedUnits = [.hour]
            value = (seconds / 3600).rounded() * 3600
        } else {
            formatter.allowedUnits = [.day]
            value = (seconds / 86_400).rounded() * 86_400
        }
        return String(localized: "about \(formatter.string(from: value) ?? "")")
    }

    /// The engine writes times as 2026-12-03T10:00:00+00:00 or ...Z.
    public static func date(_ stamp: String) -> Date? {
        if stamp.isEmpty { return nil }
        if let date = ISO8601DateFormatter().date(from: stamp) { return date }
        let fractional = ISO8601DateFormatter()
        fractional.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return fractional.date(from: stamp)
    }

    public static func date(seconds: Double) -> Date? {
        seconds > 0 ? Date(timeIntervalSince1970: seconds) : nil
    }

    /// "never", "just now", "5 minutes ago", "yesterday", ...
    public static func ago(_ date: Date?, now: Date = Date()) -> String {
        guard let date else { return String(localized: "never") }
        if now.timeIntervalSince(date) < 60 { return String(localized: "just now") }
        let formatter = RelativeDateTimeFormatter()
        formatter.dateTimeStyle = .named
        return formatter.localizedString(for: date, relativeTo: now)
    }

    public static func ago(_ stamp: String, now: Date = Date()) -> String {
        ago(date(stamp), now: now)
    }

    /// A date for a list of versions: "3 Dec 2026 at 10:00".
    public static func full(_ stamp: String) -> String {
        guard let date = date(stamp) else { return stamp }
        return date.formatted(date: .abbreviated, time: .shortened)
    }
}
