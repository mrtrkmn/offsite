import Foundation

/// Why a remembered folder or drive could not be opened as it was.
public enum BookmarkProblem: Equatable, Sendable {
    /// Found, but somewhere else now.
    case moved(to: String)
    /// Not found: deleted, or on a drive that is not plugged in.
    case missing
}

/// The folders and drives the person chose, remembered between launches.
/// The sandboxed App Store build can only reach what the person picked, so
/// each pick is kept as a bookmark and opened again when the app starts.
public final class Bookmarks: @unchecked Sendable {
    private let file: URL
    private let security: Bool
    private let lock = NSLock()
    /// What is open now, by the path it resolved to.
    private var opened: [String: URL] = [:]

    /// `file`: where they are kept, as JSON `{path: bookmark}`.
    /// `security: false` keeps plain bookmarks, for tests outside the sandbox.
    public init(file: URL, security: Bool = true) {
        self.file = file
        self.security = security
    }

    public func remember(_ url: URL) throws {
        let data = try url.bookmarkData(options: security ? [.withSecurityScope] : [], includingResourceValuesForKeys: nil, relativeTo: nil)
        lock.lock()
        defer { lock.unlock() }
        var all = load()
        all[url.path] = data
        try save(all)
    }

    public func forget(path: String) {
        lock.lock()
        defer { lock.unlock() }
        var all = load()
        guard all.removeValue(forKey: path) != nil else { return }
        try? save(all)
    }

    /// Resolve every bookmark without mounting volumes, start access to those
    /// found, and return the problems by the path they were saved under.
    public func openAll() -> [String: BookmarkProblem] {
        lock.lock()
        defer { lock.unlock() }
        var all = load()
        var problems: [String: BookmarkProblem] = [:]
        var changed = false
        let options: URL.BookmarkResolutionOptions = security ? [.withoutUI, .withoutMounting, .withSecurityScope] : [.withoutUI, .withoutMounting]
        for (path, data) in all {
            var stale = false
            guard let url = try? URL(resolvingBookmarkData: data, options: options, relativeTo: nil, bookmarkDataIsStale: &stale),
                  FileManager.default.fileExists(atPath: url.path) else {
                problems[path] = .missing
                continue
            }
            if security, opened[url.path] == nil, url.startAccessingSecurityScopedResource() {
                opened[url.path] = url
            }
            if stale, let fresh = try? url.bookmarkData(options: security ? [.withSecurityScope] : [], includingResourceValuesForKeys: nil, relativeTo: nil) {
                all[path] = fresh
                changed = true
            }
            // The same place can be spelled two ways (/var and /private/var).
            let now = url.resolvingSymlinksInPath().path
            if now != URL(fileURLWithPath: path).resolvingSymlinksInPath().path {
                problems[path] = .moved(to: now)
            }
        }
        if changed { try? save(all) }
        return problems
    }

    public func closeAll() {
        lock.lock()
        defer { lock.unlock() }
        for url in opened.values { url.stopAccessingSecurityScopedResource() }
        opened = [:]
    }

    private func load() -> [String: Data] {
        guard let data = try? Data(contentsOf: file) else { return [:] }
        return (try? JSONDecoder().decode([String: Data].self, from: data)) ?? [:]
    }

    private func save(_ all: [String: Data]) throws {
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys, .prettyPrinted]
        try encoder.encode(all).write(to: file, options: .atomic)
    }
}
