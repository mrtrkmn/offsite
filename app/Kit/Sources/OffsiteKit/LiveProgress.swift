import Foundation

/// The engine's report on the sync running now (`offsite progress --json`).
/// The app only shows it; every number comes from the engine.
public struct LiveProgress: Codable, Equatable, Sendable {
    public var runId: String
    public var pid: Int32
    public var item: String
    public var itemIndex: Int
    public var itemCount: Int
    /// "scanning", "checking", "uploading", "storing_on_drive" or "finishing".
    public var phase: String
    public var drive: String?
    public var filesDone: Int64
    public var filesTotal: Int64
    public var bytesDone: Int64
    public var bytesTotal: Int64
    public var bytesPerSecond: Double?
    public var filesPerMinute: Double?
    public var etaSeconds: Double?
    /// "bytes" or "files": which limit the time left comes from.
    public var etaLimitedBy: String?
    public var currentFile: String?
    public var lastErrorCount: Int64

    enum CodingKeys: String, CodingKey {
        case runId = "run_id", pid, item, itemIndex = "item_index", itemCount = "item_count", phase, drive
        case filesDone = "files_done", filesTotal = "files_total", bytesDone = "bytes_done", bytesTotal = "bytes_total"
        case bytesPerSecond = "bytes_per_second", filesPerMinute = "files_per_minute"
        case etaSeconds = "eta_seconds", etaLimitedBy = "eta_limited_by", currentFile = "current_file"
        case lastErrorCount = "last_error_count"
    }

    public init(item: String, phase: String, itemIndex: Int = 1, itemCount: Int = 1, drive: String? = nil,
                filesDone: Int64 = 0, filesTotal: Int64 = 0, bytesDone: Int64 = 0, bytesTotal: Int64 = 0,
                bytesPerSecond: Double? = nil, filesPerMinute: Double? = nil, etaSeconds: Double? = nil,
                etaLimitedBy: String? = nil, currentFile: String? = nil, lastErrorCount: Int64 = 0) {
        self.runId = ""
        self.pid = 0
        self.item = item
        self.itemIndex = itemIndex
        self.itemCount = itemCount
        self.phase = phase
        self.drive = drive
        self.filesDone = filesDone
        self.filesTotal = filesTotal
        self.bytesDone = bytesDone
        self.bytesTotal = bytesTotal
        self.bytesPerSecond = bytesPerSecond
        self.filesPerMinute = filesPerMinute
        self.etaSeconds = etaSeconds
        self.etaLimitedBy = etaLimitedBy
        self.currentFile = currentFile
        self.lastErrorCount = lastErrorCount
    }

    // --- what the panel says ------------------------------------------------------

    /// How far along, 0...1; nil while it cannot be known (an indeterminate bar).
    public var fraction: Double? {
        switch phase {
        case "scanning": return nil
        case "storing_on_drive": return bytesTotal > 0 ? min(1, Double(bytesDone) / Double(bytesTotal)) : nil
        default:
            if bytesTotal > 0 { return min(1, Double(bytesDone) / Double(bytesTotal)) }
            if filesTotal > 0 { return min(1, Double(filesDone) / Double(filesTotal)) }
            return phase == "finishing" ? nil : 0
        }
    }

    /// One calm line: what is being done.
    public var headline: String {
        switch phase {
        case "scanning": return String(localized: "Looking for changes in \(item)…")
        case "checking": return String(localized: "Checking what is already on Drive…")
        case "storing_on_drive": return String(localized: "Storing a version on \(drive ?? String(localized: "the drive"))")
        case "finishing": return String(localized: "Finishing \(item)…")
        default: return String(localized: "Backing up \(item)")
        }
    }

    /// "Item 1 of 3", only when several items are in this run.
    public var place: String? {
        itemCount > 1 ? String(localized: "Item \(itemIndex) of \(itemCount)") : nil
    }

    /// "31,204 of 177,676 files · 2.4 GB of 11.8 GB", or while checking
    /// "17,796 of 177,719 files checked"; nil while scanning.
    public var counts: String? {
        if phase == "checking" {
            return filesTotal > 0 ? String(localized: "\(Format.number(filesDone)) of \(Format.files(filesTotal)) checked") : nil
        }
        var parts: [String] = []
        if filesTotal > 0 {
            parts.append(String(localized: "\(Format.number(filesDone)) of \(Format.files(filesTotal))"))
        }
        if bytesTotal > 0 {
            parts.append(String(localized: "\(Format.bytes(bytesDone)) of \(Format.bytes(bytesTotal))"))
        }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    /// A time left worth showing: known, and not beyond a week.
    public var believableEta: Double? {
        etaSeconds.flatMap { $0 <= 7 * 86_400 ? $0 : nil }
    }

    /// "1.2 MB/s · 210 files/min · about 11 hours left", or "Estimating…".
    /// Nil while checking what is already on Drive: no speed is measured then.
    public var pace: String? {
        guard ["uploading", "storing_on_drive"].contains(phase) else { return nil }
        guard let eta = believableEta else { return String(localized: "Estimating…") }
        var parts: [String] = []
        if let rate = bytesPerSecond, rate > 0 { parts.append(Format.rate(bytesPerSecond: rate)) }
        if let rate = filesPerMinute, rate > 0, filesTotal > 0 { parts.append(Format.rate(filesPerMinute: rate)) }
        parts.append(String(localized: "\(Format.timeLeft(seconds: eta)) left"))
        return parts.joined(separator: " · ")
    }

    /// For the menu bar icon's tooltip: "Backing up Documents · 18% · about 11 hours left".
    public var short: String {
        var parts = [headline]
        if let fraction, phase != "checking" {
            parts.append(fraction.formatted(.percent.precision(.fractionLength(0))))
        }
        if let eta = believableEta, phase != "checking" { parts.append(String(localized: "\(Format.timeLeft(seconds: eta)) left")) }
        return parts.joined(separator: " · ")
    }
}
