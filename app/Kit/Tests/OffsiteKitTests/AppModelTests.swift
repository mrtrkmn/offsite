import XCTest
@testable import OffsiteKit

/// Drives the app's model the way the panel's buttons do, against the real
/// engine binary. A local folder stands in for Google Drive (through rclone)
/// and another for an external drive; nothing real is touched.
@MainActor
final class AppModelTests: XCTestCase {
    var root: URL!
    var model: AppModel!
    var hasRclone = false

    override func setUp() async throws {
        (root, model, hasRclone) = try Self.rig()
    }

    /// A model on the real engine, in a fresh folder, with Google Drive played
    /// by a local rclone alias ("fake:macOS") when rclone is installed.
    static func rig() throws -> (root: URL, model: AppModel, hasRclone: Bool) {
        var hasRclone = false
        let engine = try XCTUnwrap(Self.engineBinary(), "build the engine first: cargo build")
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("gikit-\(UUID().uuidString)").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: root.appendingPathComponent("drive"), withIntermediateDirectories: true)
        var env = [
            "OFFSITE_HOME": root.appendingPathComponent("home").path,
            "RCLONE_CONFIG": root.appendingPathComponent("rclone.conf").path,
            "OFFSITE_PASSWORD": "test password",  // keeps the real keychain out of it
            "OFFSITE_PYTHON": "/usr/bin/false",   // no real phone is asked
        ]
        env["PATH"] = "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin"
        if let rclone = ["/opt/homebrew/bin/rclone", "/usr/local/bin/rclone"].first(where: FileManager.default.isExecutableFile) {
            hasRclone = true
            let made = Process()
            made.executableURL = URL(fileURLWithPath: rclone)
            made.arguments = ["config", "create", "fake", "alias", "remote=\(root.appendingPathComponent("drive").path)"]
            made.environment = env
            made.standardOutput = FileHandle.nullDevice
            made.standardError = FileHandle.nullDevice
            try made.run()
            made.waitUntilExit()
            try "remote = \"fake:macOS\"\nphone_engine = \"pymobiledevice3\"\n".write(
                to: root.appendingPathComponent("config.toml"), atomically: true, encoding: .utf8)
        }
        let model = AppModel(engine: Engine(binary: engine, configPath: root.appendingPathComponent("config.toml").path, environment: env))
        return (root, model, hasRclone)
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    static func engineBinary() -> URL? {
        if let given = ProcessInfo.processInfo.environment["OFFSITE_ENGINE"] {
            return URL(fileURLWithPath: given)
        }
        let repo = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        let built = repo.appendingPathComponent("target/debug/offsite")
        return FileManager.default.isExecutableFile(atPath: built.path) ? built : nil
    }

    func folder(_ name: String, _ files: [String: String]) throws -> URL {
        let dir = root.appendingPathComponent("src/\(name)")
        for (rel, text) in files {
            let file = dir.appendingPathComponent(rel)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try text.write(to: file, atomically: true, encoding: .utf8)
        }
        return dir
    }

    func read(_ url: URL) -> String? { try? String(contentsOf: url, encoding: .utf8) }

    // --- the panel's actions ---------------------------------------------------

    func testPreviewBeforeAddingRegistersNothing() async throws {
        let docs = try folder("Docs", ["a.txt": "one", "sub/b.txt": "two", "junk.tmp": "x"])
        let found = await model.previewFolder(docs)
        let preview = try XCTUnwrap(found, model.notice?.text ?? "no preview")
        XCTAssertEqual(preview.totalFiles, 2)
        XCTAssertEqual(preview.totalBytes, 6)
        XCTAssertEqual(preview.ignored, 1)
        await model.refresh()
        XCTAssertEqual(model.status?.items.isEmpty, true)
    }

    func testStatusLoadsAndReportsSignIn() async throws {
        await model.refresh()
        let status = try XCTUnwrap(model.status, model.notice?.text ?? "no status")
        XCTAssertEqual(status.signedIn, hasRclone)
        XCTAssertTrue(status.items.isEmpty)
        XCTAssertFalse(status.phone.connected)
    }

    func testAddFolderShowsPreviewThenSyncsPausesResumesAndRemoves() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        let docs = try folder("Docs", ["a.txt": "one", "sub/b.txt": "two", "junk.tmp": "x"])
        await model.addFolder(docs, password: nil)
        XCTAssertEqual(model.status?.items.map(\.name), ["Docs"])
        XCTAssertEqual(model.notice?.isError, false)
        XCTAssertTrue(model.notice?.text.contains("2 files") ?? false, model.notice?.text ?? "")
        XCTAssertTrue(model.notice?.text.contains("1 ignored") ?? false, model.notice?.text ?? "")

        await model.syncNow()
        XCTAssertEqual(read(root.appendingPathComponent("drive/macOS/Docs/sub/b.txt")), "two")
        XCTAssertNil(read(root.appendingPathComponent("drive/macOS/Docs/junk.tmp")))
        let item = try XCTUnwrap(model.status?.items.first)
        XCTAssertEqual(item.files, 2)
        XCTAssertFalse(item.lastSync.isEmpty)
        XCTAssertEqual(model.summary.kind, .ok)

        await model.setPaused(item, true)
        XCTAssertEqual(model.status?.items.first?.paused, true)
        try "changed".write(to: docs.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
        await model.syncNow()
        XCTAssertEqual(read(root.appendingPathComponent("drive/macOS/Docs/a.txt")), "one", "a paused item is left alone")
        await model.setPaused(item, false)
        await model.syncNow()
        XCTAssertEqual(read(root.appendingPathComponent("drive/macOS/Docs/a.txt")), "changed")

        await model.remove(item)
        XCTAssertEqual(model.status?.items.count, 0)
        XCTAssertEqual(read(root.appendingPathComponent("drive/macOS/Docs/a.txt")), "changed", "the copy on Drive stays")
    }

    func testChoosingAMovedFolderAgainKeepsItsSettings() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        let docs = try folder("Docs", ["a.txt": "one"])
        await model.addFolder(docs, password: nil)
        await model.syncNow()
        await model.setPaused(try XCTUnwrap(model.status?.items.first), true)
        let moved = root.appendingPathComponent("src/Belgeler")
        try FileManager.default.moveItem(at: docs, to: moved)
        await model.relink(try XCTUnwrap(model.status?.items.first), to: moved)
        XCTAssertEqual(model.notice?.isError, false, model.notice?.text ?? "")
        let item = try XCTUnwrap(model.status?.items.first)
        XCTAssertEqual(item.name, "Docs")
        XCTAssertEqual(URL(fileURLWithPath: item.path).resolvingSymlinksInPath().path, moved.resolvingSymlinksInPath().path)
        XCTAssertTrue(item.paused, "a paused item stays paused")
        XCTAssertFalse(item.lastSync.isEmpty, "its history carries on")
    }

    func testLockedFolderIsUnreadableOnDriveAndRestoresFromGoogle() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        let secret = try folder("Private", ["secret.txt": "s3cret"])
        await model.addFolder(secret, password: "test password")
        XCTAssertEqual(model.status?.items.first?.locked, true)
        await model.syncNow()
        XCTAssertFalse(FileManager.default.fileExists(atPath: root.appendingPathComponent("drive/macOS/Private").path))
        XCTAssertTrue(FileManager.default.fileExists(atPath: root.appendingPathComponent("drive/macOS/locked/Private").path))
        let out = root.appendingPathComponent("out")
        await model.restore(try XCTUnwrap(model.status?.items.first), to: out, from: .google)
        XCTAssertEqual(read(out.appendingPathComponent("secret.txt")), "s3cret")
    }

    func testFailedSyncIsShownOnTheItemAndInTheSummary() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        let docs = try folder("Docs", ["a.txt": "one"])
        await model.addFolder(docs, password: nil)
        try FileManager.default.removeItem(at: docs)
        await model.syncNow()
        XCTAssertFalse(model.status?.items.first?.lastError.isEmpty ?? true)
        XCTAssertEqual(model.summary.kind, .attention)
        XCTAssertEqual(model.notice?.isError, true)
    }

    func testExternalDriveKeepsVersionsAndRestoresAnEarlierOne() async throws {
        let docs = try folder("Docs", ["a.txt": "one"])
        let volume = root.appendingPathComponent("Volumes/T7")
        try FileManager.default.createDirectory(at: volume, withIntermediateDirectories: true)
        await model.addDrive(volume, password: "test password")
        XCTAssertEqual(model.status?.drives.map(\.name), ["T7"])
        XCTAssertEqual(model.status?.drives.first?.connected, true)

        await model.addFolder(docs, password: nil)
        await model.syncNow()
        try "one, changed".write(to: docs.appendingPathComponent("a.txt"), atomically: true, encoding: .utf8)
        await model.syncNow()
        let item = try XCTUnwrap(model.status?.items.first)
        XCTAssertFalse(item.drives["T7"]?.lastSync.isEmpty ?? true)
        let versions = await model.versions(of: item)
        XCTAssertEqual(versions.count, 2)

        let earlier = root.appendingPathComponent("earlier")
        await model.restore(item, to: earlier, from: .drive(name: "T7", version: versions[0].id))
        XCTAssertEqual(read(earlier.appendingPathComponent("a.txt")), "one")
        let latest = root.appendingPathComponent("latest")
        await model.restore(item, to: latest, from: .drive(name: "T7", version: nil))
        XCTAssertEqual(read(latest.appendingPathComponent("a.txt")), "one, changed")

        // Unplugged: shown as not connected, and not as a problem.
        try FileManager.default.moveItem(at: volume, to: root.appendingPathComponent("unplugged"))
        await model.syncNow()
        XCTAssertEqual(model.status?.drives.first?.connected, false)
        XCTAssertEqual(model.status?.drives.first?.lastError, "")
        try FileManager.default.moveItem(at: root.appendingPathComponent("unplugged"), to: volume)

        await model.checkDrive("T7")
        XCTAssertEqual(model.notice?.isError, false)
        await model.removeDrive("T7")
        XCTAssertEqual(model.status?.drives.count, 0)
        XCTAssertTrue(FileManager.default.fileExists(atPath: volume.appendingPathComponent("offsite/config").path), "the backups stay on the drive")
    }

    func testLookingInsideAnItemShowsWhatIsBackedUp() async throws {
        let docs = try folder("Docs", ["b.txt": "12345", "junk.tmp": "x", "sub/c.txt": "1", "node_modules/i.js": "x"])
        await model.addFolder(docs, password: nil)
        let item = try XCTUnwrap(model.status?.items.first)
        let top = await model.files(of: item, in: "")
        XCTAssertEqual(top.map(\.name), ["sub", "b.txt"], "ignored files and folders are left out")
        XCTAssertEqual(top.map(\.folder), [true, false])
        XCTAssertEqual(top[1].size, 5)
        XCTAssertEqual(top[1].url.resolvingSymlinksInPath().path, docs.appendingPathComponent("b.txt").resolvingSymlinksInPath().path)
        let inner = await model.files(of: item, in: "sub")
        XCTAssertEqual(inner.map(\.name), ["c.txt"])
        // Something that is not a backed-up folder gives nothing rather than an alarm.
        let none = await model.files(of: item, in: "node_modules")
        XCTAssertTrue(none.isEmpty)
    }

    func testIgnoreRulesFileIsCreatedForEditing() async throws {
        let url = await model.ignoreFile()
        let text = try String(contentsOf: try XCTUnwrap(url), encoding: .utf8)
        XCTAssertTrue(text.hasPrefix("#"))
    }

    func testEngineErrorsBecomeReadableNotices() async throws {
        await model.addFolder(root.appendingPathComponent("does-not-exist"), password: nil)
        XCTAssertEqual(model.notice?.isError, true)
        XCTAssertTrue(model.notice?.text.contains("does not exist") ?? false, model.notice?.text ?? "")
        XCTAssertFalse(model.notice?.text.contains("offsite: error:") ?? true, "the prefix is for terminals")
    }

    // --- words on the panel ----------------------------------------------------

    func testDriveLinesNeverPutNeverIntoASentence() {
        let twoDaysAgo = ISO8601DateFormatter().string(from: Date().addingTimeInterval(-2 * 86_400))
        var drive = Drive(name: "T7", path: "/Volumes/T7", connected: true, lastSeen: "", lastBackup: "", lastCheck: "", lastError: "")
        XCTAssertEqual(drive.statusLine(), "Connected · no backup yet")
        XCTAssertEqual(drive.statusLine(showingCheck: true), "Connected · no backup yet")
        drive.lastCheck = twoDaysAgo
        XCTAssertEqual(drive.statusLine(showingCheck: true), "Connected · no backup yet · checked 2 days ago")
        drive.lastBackup = twoDaysAgo
        XCTAssertEqual(drive.statusLine(), "Connected · backed up 2 days ago")
        drive.connected = false
        XCTAssertEqual(drive.statusLine(showingCheck: true), "Not connected")
        drive.lastSeen = twoDaysAgo
        XCTAssertEqual(drive.statusLine(), "Not connected · last seen 2 days ago")
        drive.lastError = "The drive is full."
        XCTAssertEqual(drive.statusLine(), "The drive is full.")
    }

    func testTimesAndSizesReadNaturally() {
        XCTAssertTrue(Format.bytes(2_100_000_000).hasSuffix("GB"))
        XCTAssertEqual(Format.files(1), "1 file")
        XCTAssertTrue(Format.files(1204).hasSuffix("files"))
        XCTAssertNotNil(Format.date("2026-12-03T10:00:00+00:00"))
        XCTAssertNotNil(Format.date("2026-12-03T10:00:00Z"))
        XCTAssertNotNil(Format.date("2026-12-03T13:02:24.192399Z"), "fractions of a second are tolerated")
        XCTAssertNil(Format.date(""))
        XCTAssertEqual(Format.ago("", now: Date()), "never")
    }

    func testLiveProgressIsReadFromTheEngineAndEndsCleanly() async throws {
        let home = root.appendingPathComponent("home")
        try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
        await model.pollProgress()
        XCTAssertNil(model.progress)
        let live = """
        {"run_id": "r1", "pid": \(getpid()), "started_at": "", "updated_at": "", "item": "Documents",
         "item_index": 1, "item_count": 3, "phase": "uploading", "drive": null,
         "files_done": 31204, "files_total": 177676, "bytes_done": 2400000000, "bytes_total": 11800000000,
         "bytes_per_second": 1200000.0, "files_per_minute": 210.0, "eta_seconds": 39600,
         "eta_limited_by": "files", "current_file": "a/b.txt", "last_error_count": 0}
        """
        try live.write(to: home.appendingPathComponent("progress.json"), atomically: true, encoding: .utf8)
        await model.pollProgress()
        XCTAssertEqual(model.progress?.item, "Documents")
        XCTAssertEqual(model.progress?.filesTotal, 177_676)
        XCTAssertEqual(model.summary.kind, .working)
        XCTAssertEqual(model.summary.text, "Backing up Documents")
        XCTAssertTrue(model.shouldWatch)
        await model.refresh()
        XCTAssertEqual(model.status?.progress?.itemCount, 3, "status carries it too")
        try FileManager.default.removeItem(at: home.appendingPathComponent("progress.json"))
        await model.pollProgress()
        XCTAssertNil(model.progress)
        XCTAssertFalse(model.shouldWatch)
    }

    func testProgressWordsAreCalmAndRounded() {
        var p = LiveProgress(item: "Documents", phase: "uploading", itemIndex: 1, itemCount: 3,
                             filesDone: 31_204, filesTotal: 177_676, bytesDone: 2_400_000_000, bytesTotal: 11_800_000_000,
                             bytesPerSecond: 1_234_567, filesPerMinute: 213.4, etaSeconds: 11 * 3600 + 1_000,
                             etaLimitedBy: "files", currentFile: "Projects/crawler/out/page-000123.json")
        XCTAssertEqual(p.headline, "Backing up Documents")
        XCTAssertEqual(p.place, "Item 1 of 3")
        XCTAssertEqual(p.counts, "\(Format.number(31_204)) of \(Format.files(177_676)) · \(Format.bytes(2_400_000_000)) of \(Format.bytes(11_800_000_000))")
        XCTAssertEqual(p.pace, "\(Format.bytes(1_234_567))/s · 210 files/min · about 11 hours left")
        XCTAssertEqual(p.fraction ?? 0, 2.4 / 11.8, accuracy: 0.0001)
        let percent = 0.2034.formatted(.percent.precision(.fractionLength(0)))
        XCTAssertTrue(p.short.hasPrefix("Backing up Documents · \(percent)"), p.short)

        p.etaSeconds = nil
        XCTAssertEqual(p.pace, "Estimating…")
        p.etaSeconds = 37_136_136
        XCTAssertEqual(p.pace, "Estimating…", "never 'about 430 days'")
        p.phase = "scanning"
        XCTAssertNil(p.fraction, "indeterminate while looking for changes")
        XCTAssertEqual(p.headline, "Looking for changes in Documents…")
        XCTAssertNil(p.pace)
        p.phase = "checking"
        XCTAssertEqual(p.headline, "Checking what is already on Drive…")
        let checking = LiveProgress(item: "Documents", phase: "checking", filesDone: 17_796, filesTotal: 177_719,
                                    bytesDone: 600_000, bytesTotal: 11_800_000_000, bytesPerSecond: 563, etaSeconds: 2_084_168)
        XCTAssertEqual(checking.counts, "\(Format.number(17_796)) of \(Format.files(177_719)) checked")
        XCTAssertNil(checking.pace, "no speed or time left while checking")
        XCTAssertFalse(checking.short.contains("left"))
        let drive = LiveProgress(item: "Documents", phase: "storing_on_drive", drive: "Personal", bytesDone: 1, bytesTotal: 4)
        XCTAssertEqual(drive.headline, "Storing a version on Personal")
        XCTAssertEqual(drive.counts, "\(Format.bytes(1)) of \(Format.bytes(4))", "no file counts on a drive")
        XCTAssertNil(drive.place)
    }

    func testDurationsRatesAndNamesForPeople() {
        XCTAssertEqual(Format.timeLeft(seconds: 20), "less than a minute")
        XCTAssertEqual(Format.timeLeft(seconds: 25 * 60 + 10), "about 25 minutes")
        XCTAssertEqual(Format.timeLeft(seconds: 61), "about 1 minute")
        XCTAssertEqual(Format.timeLeft(seconds: 11 * 3600 + 900), "about 11 hours")
        XCTAssertEqual(Format.timeLeft(seconds: 100 * 60), "about 2 hours")
        XCTAssertEqual(Format.timeLeft(seconds: 3 * 86_400), "about 3 days")
        XCTAssertEqual(Format.number(177_676), 177_676.formatted(.number))
        XCTAssertEqual(Format.rate(filesPerMinute: 213.4), "210 files/min")
        XCTAssertEqual(Format.rate(filesPerMinute: 3.6), "4 files/min")
        XCTAssertTrue(Format.rate(bytesPerSecond: 1_200_000).hasSuffix("/s"))
    }

    func testNothingSyncedForAWeekNeedsAttention() {
        let old = ISO8601DateFormatter().string(from: Date().addingTimeInterval(-8 * 86_400))
        let item = Item(name: "Docs", path: "/x", locked: false, paused: false, useDefaults: true, lastSync: old, lastError: "", files: 1, bytes: 1, drives: [:])
        XCTAssertTrue(AppModel.isStale([item], now: Date()))
        let fresh = Item(name: "Docs", path: "/x", locked: false, paused: false, useDefaults: true, lastSync: ISO8601DateFormatter().string(from: Date()), lastError: "", files: 1, bytes: 1, drives: [:])
        XCTAssertFalse(AppModel.isStale([fresh], now: Date()))
        XCTAssertFalse(AppModel.isStale([], now: Date()))
    }
}
