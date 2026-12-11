import Foundation

// What the engine prints with --json. Field names follow its output.

public struct Space: Codable, Equatable, Sendable {
    public var total: Int64?
    public var used: Int64?
    public var free: Int64?
}

/// Last result for one item on one external drive.
public struct DriveState: Codable, Equatable, Sendable {
    public var lastSync: String
    public var lastError: String
    enum CodingKeys: String, CodingKey {
        case lastSync = "last_sync", lastError = "last_error"
    }
}

/// One synced folder or file.
public struct Item: Codable, Equatable, Identifiable, Sendable {
    public var name: String
    public var path: String
    public var locked: Bool
    public var paused: Bool
    public var useDefaults: Bool
    public var lastSync: String
    public var lastError: String
    public var files: Int64
    public var bytes: Int64
    public var drives: [String: DriveState]
    public var id: String { name }
    enum CodingKeys: String, CodingKey {
        case name, path, locked, paused, files, bytes, drives
        case useDefaults = "use_defaults", lastSync = "last_sync", lastError = "last_error"
    }
}

/// An external drive that holds a backup store.
public struct Drive: Codable, Equatable, Identifiable, Sendable {
    public var name: String
    public var path: String
    public var connected: Bool
    public var lastSeen: String
    public var lastBackup: String
    public var lastCheck: String
    public var lastError: String
    public var id: String { name }
    enum CodingKeys: String, CodingKey {
        case name, path, connected
        case lastSeen = "last_seen", lastBackup = "last_backup", lastCheck = "last_check", lastError = "last_error"
    }
}

extension Drive {
    /// The line under a drive's name: its error if it has one, otherwise
    /// whether it is connected and when it was last backed up to or seen.
    /// A time that never happened is left out rather than written as "never".
    public func statusLine(showingCheck: Bool = false) -> String {
        if !lastError.isEmpty { return lastError }
        guard connected else {
            return lastSeen.isEmpty ? String(localized: "Not connected") : String(localized: "Not connected · last seen \(Format.ago(lastSeen))")
        }
        let line = lastBackup.isEmpty ? String(localized: "Connected · no backup yet") : String(localized: "Connected · backed up \(Format.ago(lastBackup))")
        guard showingCheck, !lastCheck.isEmpty else { return line }
        return line + String(localized: " · checked \(Format.ago(lastCheck))")
    }
}

public struct Phone: Codable, Equatable, Sendable {
    /// Seconds since 1970; 0 means never.
    public var lastBackup: Double
    public var lastUpload: Double
    public var scope: String
    public var udid: String
    public var connected: Bool
    enum CodingKeys: String, CodingKey {
        case scope, udid, connected
        case lastBackup = "last_backup", lastUpload = "last_upload"
    }
}

public struct Schedule: Codable, Equatable, Sendable {
    public var installed: Bool
}

public struct Status: Codable, Equatable, Sendable {
    /// rclone destination such as "gdrive:macOS"; empty before sign-in.
    public var remote: String
    public var signedIn: Bool
    public var drive: Space?
    public var items: [Item]
    public var drives: [Drive]
    public var schedule: Schedule
    public var phone: Phone
    /// The sync running now; nil when idle (or from an engine without it).
    public var progress: LiveProgress?
    private var signInNeededField: Bool?
    /// Google no longer accepts the sign-in (App Store build): sign in again.
    /// False from an engine that does not say.
    public var signInNeeded: Bool { signInNeededField ?? false }
    enum CodingKeys: String, CodingKey {
        case remote, drive, items, drives, schedule, phone, progress
        case signedIn = "signed_in", signInNeededField = "sign_in_needed"
    }

    /// The Drive folder everything goes into, e.g. "macOS".
    public var driveFolder: String {
        remote.split(separator: ":", maxSplits: 1).dropFirst().first.map(String.init) ?? ""
    }
}

/// What the first sync of a newly added item will do.
public struct Preview: Codable, Equatable, Sendable {
    public var totalFiles: Int64
    public var totalBytes: Int64
    public var ignored: Int64
    enum CodingKeys: String, CodingKey {
        case ignored
        case totalFiles = "total_files", totalBytes = "total_bytes"
    }
}

public struct Added: Codable, Sendable {
    public var item: Item
    public var preview: Preview
    /// Files already on Google Drive under this name, counted as backed up
    /// (a folder restored from an earlier backup); nil from older engines.
    public var adopted: Int?
}

public struct DriveResult: Codable, Equatable, Sendable {
    public var drive: String
    public var state: String
    public var error: String?
}

public struct SyncResult: Codable, Equatable, Sendable {
    public var name: String
    public var state: String
    public var uploaded: Int64?
    public var removed: Int64?
    public var error: String?
    public var drives: [DriveResult]?

    public var problems: [String] {
        var found: [String] = []
        if state == "failed" { found.append(error ?? String(localized: "failed")) }
        for drive in drives ?? [] where drive.state == "failed" {
            found.append("\(drive.drive): \(drive.error ?? String(localized: "failed"))")
        }
        return found
    }
}

/// An earlier version of an item on an external drive.
public struct Version: Codable, Equatable, Identifiable, Sendable {
    public var drive: String
    public var id: String
    public var time: String
    public var series: String
    public var files: Int64
    public var bytes: Int64
}

/// One backed-up file or folder inside an item.
public struct Entry: Codable, Equatable, Identifiable, Sendable {
    public var name: String
    /// Where it is on this Mac.
    public var path: String
    public var folder: Bool
    public var size: Int64
    /// Seconds since 1970.
    public var modified: Double
    public var id: String { path }
    public var url: URL { URL(fileURLWithPath: path) }
}

struct Listing: Codable {
    var entries: [Entry]
}

/// Backups found on Google Drive and the plugged-in drives, whether or not
/// they are set up on this Mac (`offsite discover`).
public struct Discovered: Codable, Equatable, Sendable {
    /// nil when Google Drive cannot be reached or nobody is signed in.
    public var googleDrive: [FoundItem]?
    public var drives: [FoundOnDrive]
    enum CodingKeys: String, CodingKey {
        case drives
        case googleDrive = "google_drive"
    }
}

/// An item on Google Drive; `versions` are the times of its earlier copies
/// (not listed for a locked item).
public struct FoundItem: Codable, Equatable, Sendable, Identifiable {
    public var name: String
    public var locked: Bool
    public var versions: [String]
    public var id: String { name }
}

public struct FoundOnDrive: Codable, Equatable, Sendable {
    public var drive: String
    public var items: [FoundSeries]
}

/// An item's versions on one drive.
public struct FoundSeries: Codable, Equatable, Sendable {
    public var name: String
    public var snapshots: Int
    public var latest: String
}

/// What Google Drive holds under a name, as far as `discover` could tell.
public enum GoogleCopy: Equatable, Sendable {
    case locked
    case unlocked
    /// Google Drive answered and holds nothing under this name.
    case none
    /// Google Drive could not be asked: it may hold a locked copy.
    case unknown
}

extension Discovered {
    /// Names are matched without regard to case, as the engine matches them.
    public func googleCopy(of name: String) -> GoogleCopy {
        guard let googleDrive else { return .unknown }
        guard let found = googleDrive.first(where: { $0.name.caseInsensitiveCompare(name) == .orderedSame }) else { return .none }
        return found.locked ? .locked : .unlocked
    }
}
