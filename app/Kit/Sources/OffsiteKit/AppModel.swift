import Foundation

/// A message for the person: what just happened, or what went wrong.
public struct Notice: Equatable, Sendable {
    public var text: String
    public var isError: Bool

    public init(text: String, isError: Bool) {
        self.text = text
        self.isError = isError
    }
}

/// The one-line state at the top of the panel and behind the menu bar icon.
public struct Summary: Equatable, Sendable {
    public enum Kind: Sendable { case setup, ok, working, attention }
    public var kind: Kind
    public var text: String
}

/// Where a restore reads from.
public enum RestoreSource: Equatable, Sendable {
    case google
    /// An external drive; `version` nil means the latest.
    case drive(name: String, version: String?)
}

/// Everything the panel shows and every action its buttons trigger. Each
/// action runs an engine command and then reloads the status; the engine
/// decides, this only reports.
@MainActor
public final class AppModel: ObservableObject {
    @Published public private(set) var status: Status?
    @Published public private(set) var syncing = false
    /// What is running right now, in words; nil when idle.
    @Published public private(set) var activity: String?
    @Published public var notice: Notice?
    /// The sync running now, as the engine reports it; nil when idle.
    @Published public private(set) var progress: LiveProgress?

    /// Items whose folder was moved or deleted since it was chosen, by item
    /// name (App Store build only). Drives are left out: one that is not
    /// plugged in is not a problem.
    @Published public private(set) var moved: [String: BookmarkProblem] = [:]

    public let engine: Engine
    /// The folders and drives the person chose; nil outside the sandbox.
    public let bookmarks: Bookmarks?
    private var bookmarkProblems: [String: BookmarkProblem] = [:]
    public let schedule: ScheduleMode

    public init(engine: Engine, bookmarks: Bookmarks? = nil, schedule: ScheduleMode = .launchd) {
        self.engine = engine
        self.bookmarks = bookmarks
        self.schedule = schedule
    }

    /// Open the remembered folders and drives again: at launch and whenever a
    /// drive is plugged in.
    public func reopenBookmarks() {
        guard let bookmarks else { return }
        bookmarkProblems = bookmarks.openAll()
        moved = Self.itemProblems(bookmarkProblems, items: status?.items ?? [])
    }

    /// The problems that belong to items, by item name.
    nonisolated static func itemProblems(_ problems: [String: BookmarkProblem], items: [Item]) -> [String: BookmarkProblem] {
        var found: [String: BookmarkProblem] = [:]
        for item in items {
            if let problem = problems[item.path] { found[item.name] = problem }
        }
        return found
    }

    // --- reading ---------------------------------------------------------------

    public func refresh() async {
        do {
            let fresh = try await engine.status()
            status = fresh
            progress = fresh.progress
            if bookmarks != nil { moved = Self.itemProblems(bookmarkProblems, items: fresh.items) }
        } catch {
            if status == nil { fail(error) }
        }
    }

    public var summary: Summary {
        if let progress { return Summary(kind: .working, text: progress.headline) }
        guard let status else { return Summary(kind: .setup, text: String(localized: "Starting…")) }
        if syncing { return Summary(kind: .working, text: String(localized: "Syncing…")) }
        if let activity { return Summary(kind: .working, text: activity) }
        if !status.signedIn && status.drives.isEmpty {
            return Summary(kind: .setup, text: status.remote.isEmpty ? String(localized: "Choose where backups go") : String(localized: "Google Drive is not reachable"))
        }
        if status.items.isEmpty && status.phone.lastBackup == 0 {
            return Summary(kind: .setup, text: String(localized: "Add a folder to back up"))
        }
        let failing = status.items.filter { item in
            !item.paused && (!item.lastError.isEmpty || item.drives.values.contains { !$0.lastError.isEmpty })
        }
        let sick = status.drives.filter { !$0.lastError.isEmpty }
        if !failing.isEmpty || !sick.isEmpty {
            let count = failing.count + sick.count
            return Summary(kind: .attention, text: count == 1 ? String(localized: "1 problem needs a look") : String(localized: "\(count) problems need a look"))
        }
        if Self.isStale(status.items) {
            return Summary(kind: .attention, text: String(localized: "Nothing has synced for a week"))
        }
        let last = status.items.compactMap { Format.date($0.lastSync) }.max()
        return Summary(kind: .ok, text: last.map { String(localized: "Up to date · \(Format.ago($0))") } ?? String(localized: "Ready to sync"))
    }

    /// Ask the engine how the running sync is going (it only reads a file).
    /// When a run has just ended, the rest of the picture is reloaded.
    public func pollProgress() async {
        guard let now = try? await engine.progress() else {
            if progress != nil { progress = nil; await refresh() }
            return
        }
        let ended = progress != nil && now == nil
        if now != progress { progress = now }
        if ended { await refresh() }
    }

    /// Whether the app should keep asking for progress while the panel is closed.
    public var shouldWatch: Bool { progress != nil || syncing }

    /// True when there are active items and none has synced for 7 days.
    public static func isStale(_ items: [Item], now: Date = Date()) -> Bool {
        let active = items.filter { !$0.paused }
        guard !active.isEmpty else { return false }
        let newest = active.compactMap { item in
            ([item.lastSync] + item.drives.values.map(\.lastSync)).compactMap { Format.date($0) }.max()
        }.max()
        guard let newest else { return false } // never synced yet is "new", not "stale"
        return now.timeIntervalSince(newest) > 7 * 86_400
    }

    // --- doing -----------------------------------------------------------------

    private func fail(_ error: Error) {
        notice = Notice(text: error.localizedDescription, isError: true)
    }

    /// Run one engine action, say what is going on meanwhile, reload afterwards.
    private func act(_ doing: String, done: String? = nil, _ work: () async throws -> Void) async {
        activity = doing
        do {
            try await work()
            if let done { notice = Notice(text: done, isError: false) }
        } catch {
            fail(error)
        }
        activity = nil
        await refresh()
    }

    public func syncNow(_ name: String? = nil) async {
        guard !syncing else { return }
        syncing = true
        do {
            let results = try await engine.sync(name)
            let problems = results.flatMap { result in result.problems.map { "\(result.name): \($0)" } }
            if let first = problems.first {
                notice = Notice(text: problems.count == 1 ? first : String(localized: "\(first) (and \(problems.count - 1) more)"), isError: true)
            } else if results.contains(where: { $0.state == "waiting" }) {
                notice = Notice(text: String(localized: "Google Drive cannot be reached right now. It will catch up later."), isError: false)
            } else {
                notice = nil
            }
        } catch {
            fail(error)
        }
        syncing = false
        await refresh()
    }

    /// The numbers to show before adding: files, size, ignored. Nil when the
    /// engine cannot look (the reason is shown as a notice).
    public func previewFolder(_ url: URL) async -> Preview? {
        do {
            return try await engine.previewFolder(url.path).preview
        } catch {
            fail(error)
            return nil
        }
    }

    public func addFolder(_ url: URL, password: String?) async {
        await act(String(localized: "Adding \(url.lastPathComponent)…")) {
            let added = try await self.engine.addFolder(url.path, password: password)
            try? self.bookmarks?.remember(url)
            let preview = added.preview
            self.notice = Notice(
                text: String(localized: "Added \(added.item.name): \(Format.files(preview.totalFiles)), \(Format.bytes(preview.totalBytes)), \(preview.ignored) ignored. Scheduled backups start in 10 minutes, or now with Sync Now."),
                isError: false)
        }
    }

    public func remove(_ item: Item) async {
        await act(String(localized: "Removing \(item.name)…"), done: String(localized: "Stopped syncing \(item.name). Its copies were left in place.")) {
            try await self.engine.ok(["folder", "remove", item.name])
            self.bookmarks?.forget(path: item.path)
        }
    }

    /// Back up `item` from where its folder is now, under the same name, so
    /// its history on Drive and the drives carries on.
    public func relink(_ item: Item, to url: URL, password: String?) async {
        await act(String(localized: "Updating where \(item.name) is…"), done: String(localized: "\(item.name) is backed up from \(url.path) now.")) {
            try await self.engine.ok(["folder", "remove", item.name])
            _ = try await self.engine.addFolder(url.path, name: item.name, password: password)
            self.bookmarks?.forget(path: item.path)
            try? self.bookmarks?.remember(url)
            self.bookmarkProblems[item.path] = nil
        }
    }

    public func setPaused(_ item: Item, _ paused: Bool) async {
        await act(paused ? String(localized: "Pausing…") : String(localized: "Resuming…")) {
            try await self.engine.ok(["folder", paused ? "pause" : "resume", item.name])
        }
    }

    public func versions(of item: Item) async -> [Version] {
        (try? await engine.versions(of: item.name)) ?? []
    }

    /// What is backed up directly inside `folder` of an item ("" for its top
    /// level). Ignored files are left out, as the engine decides.
    public func files(of item: Item, in folder: String) async -> [Entry] {
        // "--" so that a name starting with a dash is not read as an option.
        let arguments = ["folder", "files", "--json", "--", item.name] + (folder.isEmpty ? [] : [folder])
        guard let output = try? await engine.run(arguments), output.code == 0 else { return [] }
        return (try? JSONDecoder().decode(Listing.self, from: output.stdout))?.entries ?? []
    }

    public func restore(_ item: Item, to destination: URL, from source: RestoreSource) async {
        await act(String(localized: "Restoring \(item.name)…"), done: String(localized: "\(item.name) was restored to \(destination.path).")) {
            switch source {
            case .google:
                try await self.engine.ok(["folder", "restore", item.name, destination.path])
            case let .drive(name, version):
                let at = version.map { ["--at", $0] } ?? []
                try await self.engine.ok(["restore", item.name, destination.path, "--from", name] + at)
            }
        }
    }

    /// Google sign-in in the browser; everything then goes into `folder` on Drive.
    public func signIn(folder: String) async {
        await act(String(localized: "Waiting for the Google sign-in in your browser…"), done: String(localized: "Signed in. Files go to the Drive folder “\(folder)”.")) {
            try await self.engine.ok(["login", "--folder", folder])
        }
    }

    // --- backups made elsewhere -------------------------------------------------

    /// What is on Google Drive and the drives, including backups not set up on
    /// this Mac; nil (and a notice) when the engine could not look.
    public func discover() async -> Discovered? {
        activity = String(localized: "Looking for backups…")
        defer { activity = nil }
        do {
            return try await engine.discover()
        } catch {
            fail(error)
            return nil
        }
    }

    /// Restore a backup found on Google Drive into `destination`.
    public func restoreFound(_ name: String, to destination: URL, password: String?) async -> Bool {
        var restored = false
        await act(String(localized: "Restoring \(name)…"), done: String(localized: "\(name) was restored to \(destination.path).")) {
            let lock = password == nil ? [] : ["--password-stdin"]
            try await self.engine.ok(["folder", "restore", name, destination.path] + lock, input: password.map { $0 + "\n" })
            restored = true
        }
        return restored
    }

    /// Restore the latest version of `name` from a plugged-in drive.
    public func restoreFromDrive(_ name: String, drive: String, to destination: URL) async -> Bool {
        var restored = false
        await act(String(localized: "Restoring \(name)…"), done: String(localized: "\(name) was restored to \(destination.path).")) {
            try await self.engine.ok(["restore", name, destination.path, "--from", drive])
            restored = true
        }
        return restored
    }

    /// Back up a restored folder under its old name, so what is already on
    /// Google Drive is not uploaded again. How many files were already there;
    /// nil when it could not be added.
    public func continueBackingUp(_ url: URL, name: String, password: String?) async -> Int? {
        var adopted: Int?
        await act(String(localized: "Adding \(url.lastPathComponent)…"), done: String(localized: "\(name) is backed up from \(url.path) now.")) {
            let added = try await self.engine.addFolder(url.path, name: name, password: password)
            try? self.bookmarks?.remember(url)
            adopted = added.adopted ?? 0
        }
        return adopted
    }

    /// Google sign-in done by the app (App Store build): the engine checks the
    /// token with Google and keeps it in the keychain.
    public func signIn(clientID: String, refreshToken: String, folder: String) async {
        await act(String(localized: "Signing in to Google…"), done: String(localized: "Signed in. Files go to the Drive folder “\(folder)”.")) {
            try await self.engine.ok(["login", "--client-id", clientID, "--token-stdin", "--folder", folder], input: refreshToken + "\n")
        }
    }

    public func addDrive(_ url: URL, password: String) async {
        await act(String(localized: "Setting up \(url.lastPathComponent)…"), done: String(localized: "\(url.lastPathComponent) is set up. It is backed up to whenever it is plugged in.")) {
            try await self.engine.ok(["drive", "add", url.path, "--password-stdin"], input: password + "\n")
            try? self.bookmarks?.remember(url)
        }
    }

    public func removeDrive(_ name: String) async {
        await act(String(localized: "Removing \(name)…"), done: String(localized: "Stopped using \(name). The backups on it were left in place.")) {
            let path = self.status?.drives.first { $0.name == name }?.path
            try await self.engine.ok(["drive", "remove", name])
            if let path { self.bookmarks?.forget(path: path) }
        }
    }

    public func checkDrive(_ name: String) async {
        await act(String(localized: "Checking the backups on \(name)…"), done: String(localized: "The backups on \(name) are in order.")) {
            try await self.engine.ok(["drive", "check", name])
        }
    }

    /// Whether backups run every hour and when a drive is plugged in.
    public var isAutomatic: Bool {
        switch schedule {
        case .launchd: status?.schedule.installed ?? false
        // On unless the person turned it off: the app only runs while open.
        case let .inApp(defaults): defaults.object(forKey: "automatic") as? Bool ?? true
        }
    }

    public func setAutomatic(_ on: Bool) async {
        switch schedule {
        case .launchd:
            await act(on ? String(localized: "Turning on automatic sync…") : String(localized: "Turning off automatic sync…")) {
                try await self.engine.ok(["schedule", on ? "install" : "remove"])
            }
        case let .inApp(defaults):
            objectWillChange.send()
            defaults.set(on, forKey: "automatic")
        }
    }

    /// When the app's own hourly run last went (App Store build).
    public var lastScheduledRun: Date? {
        guard case let .inApp(defaults) = schedule else { return nil }
        return defaults.object(forKey: "lastScheduledRun") as? Date
    }

    /// One automatic run, as launchd would start it: the hourly one, or the
    /// one for a drive that was just plugged in. The engine decides what is
    /// due and records its own results and errors.
    public func runScheduled(mounted: Bool, now: Date = Date()) async {
        guard !syncing else { return }
        syncing = true
        _ = try? await engine.run(mounted ? ["auto", "--mounted"] : ["auto"])
        syncing = false
        // A drive run backs up to drives only; it does not count as the hourly run.
        if !mounted, case let .inApp(defaults) = schedule {
            defaults.set(now, forKey: "lastScheduledRun")
        }
        await refresh()
    }

    /// The file with ignore rules for all items, created if needed.
    public func ignoreFile() async -> URL? {
        struct Answer: Decodable { let path: String }
        do {
            return URL(fileURLWithPath: try await engine.json(Answer.self, ["ignore"]).path)
        } catch {
            fail(error)
            return nil
        }
    }

    public func setUpPhone(password: String) async {
        await act(String(localized: "Setting up the iPhone. Confirm on the phone if it asks…"), done: String(localized: "The iPhone is set up for encrypted backups.")) {
            try await self.engine.ok(["init", "--password-stdin"], input: password + "\n")
        }
    }

    public func backUpPhone() async {
        await act(String(localized: "Backing up the iPhone. This can take a long time…"), done: String(localized: "The iPhone was backed up.")) {
            try await self.engine.ok(["run"])
        }
    }
}
