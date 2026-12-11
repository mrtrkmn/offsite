import XCTest
@testable import OffsiteKit

/// Finding backups made on another Mac (or before this one was set up) and
/// restoring them, on the real engine with a local stand-in for Google Drive.
@MainActor
final class FindBackupsTests: XCTestCase {
    var root: URL!
    var model: AppModel!
    var hasRclone = false

    override func setUp() async throws {
        (root, model, hasRclone) = try AppModelTests.rig()
    }

    override func tearDown() async throws {
        try? FileManager.default.removeItem(at: root)
    }

    private func folder(_ name: String, _ files: [String: String]) throws -> URL {
        let dir = root.appendingPathComponent("src/\(name)")
        for (rel, text) in files {
            let file = dir.appendingPathComponent(rel)
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try text.write(to: file, atomically: true, encoding: .utf8)
        }
        return dir
    }

    private func emptyFolder(_ name: String) throws -> URL {
        let dir = root.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        return dir
    }

    private func read(_ url: URL) -> String? { try? String(contentsOf: url, encoding: .utf8) }

    /// Back an item up, then stop syncing it: its copy stays on Drive but no
    /// longer belongs to anything on this Mac.
    private func leaveOnDrive(_ name: String, _ files: [String: String], password: String? = nil) async throws {
        await model.addFolder(try folder(name, files), password: password)
        await model.syncNow()
        await model.remove(try XCTUnwrap(model.status?.items.first { $0.name == name }, model.notice?.text ?? ""))
    }

    func testDiscoverJSONIsRead() throws {
        let found = try JSONDecoder().decode(Discovered.self, from: Data("""
            {"google_drive":[{"name":"Docs","locked":false,"versions":["2026-12-01T10:00:00Z"]},
                             {"name":"Private","locked":true,"versions":[]}],
             "drives":[{"drive":"T7","items":[{"name":"Docs","snapshots":3,"latest":"2026-12-10T09:00:00Z"}]}]}
            """.utf8))
        XCTAssertEqual(found.googleDrive?.map(\.name), ["Docs", "Private"])
        XCTAssertEqual(found.googleDrive?.first?.versions.count, 1)
        XCTAssertEqual(found.googleDrive?.last?.locked, true)
        XCTAssertEqual(found.drives.first?.drive, "T7")
        XCTAssertEqual(found.drives.first?.items.first?.snapshots, 3)
        let offline = try JSONDecoder().decode(Discovered.self, from: Data(#"{"google_drive":null,"drives":[]}"#.utf8))
        XCTAssertNil(offline.googleDrive)
    }

    func testGoogleDrivesAnswerSaysWhetherABackupWasLocked() throws {
        let found = try JSONDecoder().decode(Discovered.self, from: Data("""
            {"google_drive":[{"name":"Docs","locked":false,"versions":[]},{"name":"Private","locked":true,"versions":[]}],
             "drives":[]}
            """.utf8))
        XCTAssertEqual(found.googleCopy(of: "Private"), .locked)
        XCTAssertEqual(found.googleCopy(of: "docs"), .unlocked, "names on Drive are matched as the engine matches them")
        XCTAssertEqual(found.googleCopy(of: "Pictures"), .none)
        let offline = Discovered(googleDrive: nil, drives: [])
        XCTAssertEqual(offline.googleCopy(of: "Private"), .unknown, "not reachable: it may well have been locked")
    }

    func testAWrongPasswordForALockedBackupIsNotKeptOn() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        try await leaveOnDrive("Private", ["secret.txt": "s3cret"], password: "test password")
        let copy = try folder("Copy", ["secret.txt": "s3cret"])
        let adopted = await model.continueBackingUp(copy, name: "Private", password: "a typo")
        XCTAssertNil(adopted)
        XCTAssertEqual(model.notice?.isError, true)
        XCTAssertTrue(model.notice?.text.contains("password does not open") ?? false, model.notice?.text ?? "")
        XCTAssertEqual(model.status?.items.count, 0)
    }

    func testABackupNotSetUpHereIsFoundAndRestored() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        try await leaveOnDrive("Docs", ["a.txt": "one", "sub/b.txt": "two"])
        let found = await model.discover()
        XCTAssertEqual(found?.googleDrive?.map(\.name), ["Docs"], model.notice?.text ?? "")
        let out = try emptyFolder("out")
        let restored = await model.restoreFound("Docs", to: out, password: nil)
        XCTAssertTrue(restored, model.notice?.text ?? "")
        XCTAssertEqual(read(out.appendingPathComponent("a.txt")), "one")
        XCTAssertEqual(read(out.appendingPathComponent("sub/b.txt")), "two")
    }

    func testRestoringAndCarryingOnDoesNotUploadAgain() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        try await leaveOnDrive("Docs", ["a.txt": "one", "sub/b.txt": "two"])
        let out = try emptyFolder("out")
        let restored = await model.restoreFound("Docs", to: out, password: nil)
        XCTAssertTrue(restored, model.notice?.text ?? "")
        let adopted = await model.continueBackingUp(out, name: "Docs", password: nil)
        XCTAssertEqual(adopted, 2, model.notice?.text ?? "")
        XCTAssertEqual(model.status?.items.map(\.name), ["Docs"])
        let path = try XCTUnwrap(model.status?.items.first?.path)
        XCTAssertEqual(URL(fileURLWithPath: path).resolvingSymlinksInPath().path, out.resolvingSymlinksInPath().path)
    }

    func testAWrongPasswordLeavesNothingBehind() async throws {
        try XCTSkipUnless(hasRclone, "rclone is not installed")
        try await leaveOnDrive("Private", ["secret.txt": "s3cret"], password: "test password")
        let out = try emptyFolder("out")
        let restored = await model.restoreFound("Private", to: out, password: "not the password")
        XCTAssertFalse(restored)
        XCTAssertEqual(model.notice?.isError, true)
        XCTAssertTrue(model.notice?.text.contains("password") ?? false, model.notice?.text ?? "")
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: out.path), [])
    }
}
