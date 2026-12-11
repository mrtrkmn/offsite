import XCTest
@testable import OffsiteKit

/// Folder and drive permissions remembered as bookmarks (App Store build).
/// Plain bookmarks here: the test process has no sandbox.
final class BookmarksTests: XCTestCase {
    var dir: URL!

    override func setUpWithError() throws {
        dir = FileManager.default.temporaryDirectory.appendingPathComponent("bookmarks-\(UUID().uuidString)").resolvingSymlinksInPath()
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    }

    override func tearDownWithError() throws {
        try? FileManager.default.removeItem(at: dir)
    }

    private func folder(_ name: String) throws -> URL {
        let url = dir.appendingPathComponent(name)
        try FileManager.default.createDirectory(at: url, withIntermediateDirectories: true)
        return url
    }

    private var store: URL { dir.appendingPathComponent("bookmarks.json") }

    func testRememberedFoldersOpenAgainAfterARestart() throws {
        let docs = try folder("Docs")
        try Bookmarks(file: store, security: false).remember(docs)
        XCTAssertEqual(Bookmarks(file: store, security: false).openAll(), [:])
    }

    func testAMovedFolderIsReportedWithItsNewPlace() throws {
        let a = try folder("A")
        try Bookmarks(file: store, security: false).remember(a)
        let b = dir.appendingPathComponent("B")
        try FileManager.default.moveItem(at: a, to: b)
        XCTAssertEqual(Bookmarks(file: store, security: false).openAll(), [a.path: .moved(to: b.path)])
    }

    func testADeletedFolderIsReportedMissing() throws {
        let gone = try folder("Gone")
        try Bookmarks(file: store, security: false).remember(gone)
        try FileManager.default.removeItem(at: gone)
        XCTAssertEqual(Bookmarks(file: store, security: false).openAll(), [gone.path: .missing])
    }

    func testForgottenFoldersAreNotOpened() throws {
        let docs = try folder("Docs")
        let bookmarks = Bookmarks(file: store, security: false)
        try bookmarks.remember(docs)
        bookmarks.forget(path: docs.path)
        try FileManager.default.removeItem(at: docs)
        XCTAssertEqual(Bookmarks(file: store, security: false).openAll(), [:])
    }

    func testAnUnpluggedDriveIsMissingNotAnError() throws {
        let item = try JSONDecoder().decode(Item.self, from: Data("""
            {"name":"Docs","path":"/Users/x/Docs","locked":false,"paused":false,"use_defaults":true,
             "last_sync":"","last_error":"","files":0,"bytes":0,"drives":{}}
            """.utf8))
        let problems: [String: BookmarkProblem] = ["/Volumes/T7": .missing, "/Users/x/Docs": .moved(to: "/Users/x/Docs 2")]
        XCTAssertEqual(AppModel.itemProblems(problems, items: [item]), ["Docs": .moved(to: "/Users/x/Docs 2")])
    }
}
