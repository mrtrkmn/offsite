#if canImport(Sparkle)
import Combine
import Sparkle

/// Updates through Sparkle, for the copy of Offsite downloaded from GitHub.
/// The App Store copy has no Sparkle; the App Store updates it.
@MainActor
final class Updates: ObservableObject {
    static let shared = Updates()

    /// Debug builds never look for updates: every release would look newer than them.
    #if DEBUG
    static let isActive = false
    #else
    static let isActive = true
    #endif

    @Published private(set) var canCheck = false
    @Published var automaticallyChecks: Bool {
        didSet { controller.updater.automaticallyChecksForUpdates = automaticallyChecks }
    }

    private let controller: SPUStandardUpdaterController

    private init() {
        controller = SPUStandardUpdaterController(startingUpdater: Self.isActive, updaterDelegate: nil, userDriverDelegate: nil)
        automaticallyChecks = controller.updater.automaticallyChecksForUpdates
        controller.updater.publisher(for: \.canCheckForUpdates).assign(to: &$canCheck)
    }

    func check() {
        controller.checkForUpdates(nil)
    }
}
#endif
