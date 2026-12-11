import Foundation

/// What differs between the Developer ID build and the App Store build.
enum Build {
    #if APPSTORE
    static let appStore = true
    /// The Google Drive folder backups go into unless the person picks another.
    static let driveFolder = "Offsite"
    /// The folder a drive's backup store is in.
    static let storeFolder = "offsite-appstore"
    #else
    static let appStore = false
    static let driveFolder = "macOS"
    static let storeFolder = "offsite"
    #endif

    /// The Google OAuth client the App Store build signs in with; empty until one is set up.
    static var googleClientID: String {
        (Bundle.main.object(forInfoDictionaryKey: "OffsiteGoogleClientID") as? String ?? "").trimmingCharacters(in: .whitespaces)
    }
}
