import AuthenticationServices
import OffsiteKit
import SwiftUI

/// Google sign-in in a Google window (App Store build). The engine gets only
/// the resulting refresh token, through standard input.
@MainActor
final class GoogleSignInFlow: NSObject, ASWebAuthenticationPresentationContextProviding {
    static let shared = GoogleSignInFlow()
    private var session: ASWebAuthenticationSession?

    var isAvailable: Bool { !Build.googleClientID.isEmpty }

    func start(_ model: AppModel, folder: String) {
        let clientID = Build.googleClientID
        guard !clientID.isEmpty, session == nil else { return }
        let google = GoogleSignIn(clientID: clientID)
        let attempt = google.begin()
        let session = ASWebAuthenticationSession(url: attempt.url, callbackURLScheme: google.callbackScheme) { callback, error in
            Task { @MainActor in
                self.session = nil
                if let error {
                    // Closing the window is a choice, not a problem.
                    if (error as? ASWebAuthenticationSessionError)?.code == .canceledLogin { return }
                    model.notice = Notice(text: String(localized: "Google sign-in failed: \(error.localizedDescription)"), isError: true)
                    return
                }
                guard let callback else { return }
                do {
                    let token = try await google.refreshToken(from: callback, for: attempt)
                    await model.signIn(clientID: clientID, refreshToken: token, folder: folder)
                } catch {
                    model.notice = Notice(text: error.localizedDescription, isError: true)
                }
            }
        }
        session.presentationContextProvider = self
        self.session = session
        NSApp.activate(ignoringOtherApps: true)
        if !session.start() {
            self.session = nil
        }
    }

    nonisolated func presentationAnchor(for session: ASWebAuthenticationSession) -> ASPresentationAnchor {
        MainActor.assumeIsolated {
            NSApp.keyWindow ?? NSApp.windows.first { $0.isVisible } ?? ASPresentationAnchor()
        }
    }
}
