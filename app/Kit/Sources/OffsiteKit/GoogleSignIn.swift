import CryptoKit
import Foundation

/// One sign-in in progress: the page to open and what proves the answer is
/// for this sign-in.
public struct GoogleSignInAttempt: Sendable {
    public let url: URL
    public let verifier: String
    public let state: String
}

public enum GoogleSignInError: LocalizedError, Equatable {
    /// Google or the person said no; Google's reason, e.g. "access_denied".
    case refused(String)
    /// The answer belongs to another sign-in.
    case otherAttempt
    /// Google signed in but gave no lasting access.
    case noRefreshToken
    case failed(String)

    public var errorDescription: String? {
        switch self {
        case let .refused(reason), let .failed(reason):
            String(localized: "Google sign-in failed: \(reason)")
        case .otherAttempt:
            String(localized: "Google answered a different sign-in. Try again.")
        case .noRefreshToken:
            String(localized: "Google did not give lasting access. Try again.")
        }
    }
}

/// Google sign-in for the App Store build, done by the app itself: OAuth for
/// installed apps with PKCE and no client secret, asking only for the files
/// Offsite creates (drive.file). The engine gets the refresh token.
public struct GoogleSignIn: Sendable {
    public let clientID: String
    public let tokenURL: URL

    public init(clientID: String, tokenURL: URL = URL(string: "https://oauth2.googleapis.com/token")!) {
        self.clientID = clientID
        self.tokenURL = tokenURL
    }

    /// "com.googleusercontent.apps.<the client id without .apps.googleusercontent.com>"
    public var callbackScheme: String {
        let suffix = ".apps.googleusercontent.com"
        let id = clientID.hasSuffix(suffix) ? String(clientID.dropLast(suffix.count)) : clientID
        return "com.googleusercontent.apps.\(id)"
    }

    public var redirectURI: String { "\(callbackScheme):/oauth2redirect" }

    public func begin() -> GoogleSignInAttempt {
        let verifier = Self.random()
        let state = Self.random()
        let challenge = Self.base64url(Data(SHA256.hash(data: Data(verifier.utf8))))
        var page = URLComponents(string: "https://accounts.google.com/o/oauth2/v2/auth")!
        page.queryItems = [
            URLQueryItem(name: "client_id", value: clientID),
            URLQueryItem(name: "redirect_uri", value: redirectURI),
            URLQueryItem(name: "response_type", value: "code"),
            URLQueryItem(name: "scope", value: "https://www.googleapis.com/auth/drive.file"),
            URLQueryItem(name: "code_challenge", value: challenge),
            URLQueryItem(name: "code_challenge_method", value: "S256"),
            URLQueryItem(name: "state", value: state),
            URLQueryItem(name: "prompt", value: "consent"),
        ]
        return GoogleSignInAttempt(url: page.url!, verifier: verifier, state: state)
    }

    /// The refresh token, from the URL Google sent back to `callbackScheme`.
    public func refreshToken(from callback: URL, for attempt: GoogleSignInAttempt, session: URLSession = .shared) async throws -> String {
        let answer = URLComponents(url: callback, resolvingAgainstBaseURL: false)?.queryItems ?? []
        func value(_ name: String) -> String? { answer.first { $0.name == name }?.value }
        guard value("state") == attempt.state else { throw GoogleSignInError.otherAttempt }
        if let error = value("error") { throw GoogleSignInError.refused(error) }
        guard let code = value("code"), !code.isEmpty else { throw GoogleSignInError.failed("no code came back") }

        var request = URLRequest(url: tokenURL)
        request.httpMethod = "POST"
        request.setValue("application/x-www-form-urlencoded", forHTTPHeaderField: "Content-Type")
        request.httpBody = Self.form([
            ("code", code),
            ("client_id", clientID),
            ("redirect_uri", redirectURI),
            ("grant_type", "authorization_code"),
            ("code_verifier", attempt.verifier),
        ])
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch {
            throw GoogleSignInError.failed(error.localizedDescription)
        }
        struct Tokens: Decodable {
            let refresh_token: String?
            let error: String?
            let error_description: String?
        }
        let tokens = try? JSONDecoder().decode(Tokens.self, from: data)
        if let http = response as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
            throw GoogleSignInError.failed(tokens?.error_description ?? tokens?.error ?? "HTTP \(http.statusCode)")
        }
        guard let token = tokens?.refresh_token, !token.isEmpty else { throw GoogleSignInError.noRefreshToken }
        return token
    }

    /// 32 random bytes, base64url.
    static func random() -> String {
        var generator = SystemRandomNumberGenerator()
        return base64url(Data((0..<32).map { _ in UInt8.random(in: .min ... .max, using: &generator) }))
    }

    static func base64url(_ data: Data) -> String {
        data.base64EncodedString()
            .replacingOccurrences(of: "+", with: "-")
            .replacingOccurrences(of: "/", with: "_")
            .replacingOccurrences(of: "=", with: "")
    }

    /// application/x-www-form-urlencoded
    static func form(_ fields: [(String, String)]) -> Data {
        var allowed = CharacterSet.alphanumerics
        allowed.insert(charactersIn: "-._~")
        let encoded = fields.map { name, value in
            "\(name)=\(value.addingPercentEncoding(withAllowedCharacters: allowed) ?? "")"
        }
        return Data(encoded.joined(separator: "&").utf8)
    }
}
