import XCTest
@testable import OffsiteKit

/// The App Store build has no launchd: the app itself backs up every hour
/// while it is open, and catches up once after sleep.
@MainActor
final class ScheduleTests: XCTestCase {
    let hourly = HourlySchedule()
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    var defaults: UserDefaults!
    var suite: String!

    override func setUp() async throws {
        suite = "offsite-schedule-\(UUID().uuidString)"
        defaults = UserDefaults(suiteName: suite)
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    /// A model whose engine does not exist: any engine call would fail.
    private func model() -> AppModel {
        AppModel(engine: Engine(binary: URL(fileURLWithPath: "/nonexistent/offsite")), schedule: .inApp(defaults))
    }

    func testTheFirstRunIsDueAtOnce() {
        XCTAssertTrue(hourly.isDue(lastRun: nil, now: now))
    }

    func testARunIsNotDueWithinTheHour() {
        XCTAssertFalse(hourly.isDue(lastRun: now.addingTimeInterval(-59 * 60), now: now))
        XCTAssertTrue(hourly.isDue(lastRun: now.addingTimeInterval(-60 * 60), now: now))
    }

    func testAMissedHourAfterSleepRunsOnce() async {
        let model = model()
        defaults.set(now.addingTimeInterval(-5 * 3600), forKey: "lastScheduledRun")
        XCTAssertTrue(hourly.isDue(lastRun: model.lastScheduledRun, now: now))
        await model.runScheduled(mounted: false, now: now)
        XCTAssertFalse(hourly.isDue(lastRun: model.lastScheduledRun, now: now))
    }

    func testADriveRunLeavesTheHourlyRunAlone() async {
        let model = model()
        await model.runScheduled(mounted: true, now: now)
        XCTAssertNil(model.lastScheduledRun)
    }

    func testTheInAppScheduleNeverCallsTheEngine() async {
        let model = model()
        XCTAssertTrue(model.isAutomatic, "the App Store build backs up every hour unless turned off")
        await model.setAutomatic(false)
        XCTAssertFalse(model.isAutomatic)
        await model.setAutomatic(true)
        XCTAssertTrue(model.isAutomatic)
        XCTAssertNil(model.notice)
    }
}
