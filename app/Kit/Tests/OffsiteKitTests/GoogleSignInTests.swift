import CryptoKit
import XCTest
@testable import OffsiteKit

/// Google sign-in inside the App Store build: PKCE, no client secret, and
/// only the drive.file permission. Google's token server is a stand-in here.
final class GoogleSignInTests: XCTestCase {
    let google = GoogleSignIn(clientID: "123-abc.apps.googleusercontent.com", tokenURL: URL(string: "https://token.test/token")!)
    var session: URLSession!

    override func setUp() {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [FakeTokenServer.self]
        session = URLSession(configuration: config)
        FakeTokenServer.requests = []
        FakeTokenServer.answer = Data(#"{"refresh_token":"r","access_token":"a"}"#.utf8)
    }

    private func query(_ url: URL) -> [String: String] {
        let items = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems ?? []
        return Dictionary(uniqueKeysWithValues: items.map { ($0.name, $0.value ?? "") })
    }

    private func callback(_ query: String) -> URL {
        URL(string: "\(google.callbackScheme):/oauth2redirect?\(query)")!
    }

    func testTheSignInPageAsksForDriveFileOnlyWithPKCE() {
        let attempt = google.begin()
        let asked = query(attempt.url)
        XCTAssertEqual(attempt.url.host, "accounts.google.com")
        XCTAssertEqual(attempt.url.path, "/o/oauth2/v2/auth")
        XCTAssertEqual(asked["scope"], "https://www.googleapis.com/auth/drive.file")
        XCTAssertEqual(asked["client_id"], "123-abc.apps.googleusercontent.com")
        XCTAssertEqual(asked["redirect_uri"], "com.googleusercontent.apps.123-abc:/oauth2redirect")
        XCTAssertEqual(asked["response_type"], "code")
        XCTAssertEqual(asked["code_challenge_method"], "S256")
        let digest = Data(SHA256.hash(data: Data(attempt.verifier.utf8)))
        let challenge = digest.base64EncodedString().replacingOccurrences(of: "+", with: "-").replacingOccurrences(of: "/", with: "_").replacingOccurrences(of: "=", with: "")
        XCTAssertEqual(asked["code_challenge"], challenge)
        XCTAssertEqual(asked["state"], attempt.state)
        XCTAssertEqual(asked["prompt"], "consent")
        XCTAssertEqual(attempt.verifier.count, 43, "32 random bytes, base64url without padding")
        XCTAssertNotEqual(google.begin().verifier, attempt.verifier)
    }

    func testTheCallbackSchemeIsTheReversedClientID() {
        XCTAssertEqual(google.callbackScheme, "com.googleusercontent.apps.123-abc")
        XCTAssertEqual(google.redirectURI, "com.googleusercontent.apps.123-abc:/oauth2redirect")
    }

    func testTheCodeIsExchangedForARefreshToken() async throws {
        let attempt = google.begin()
        let token = try await google.refreshToken(from: callback("state=\(attempt.state)&code=the-code"), for: attempt, session: session)
        XCTAssertEqual(token, "r")
        XCTAssertEqual(FakeTokenServer.requests.count, 1)
        let sent = FakeTokenServer.requests[0]
        XCTAssertEqual(sent["code"], "the-code")
        XCTAssertEqual(sent["code_verifier"], attempt.verifier)
        XCTAssertEqual(sent["grant_type"], "authorization_code")
        XCTAssertEqual(sent["client_id"], "123-abc.apps.googleusercontent.com")
        XCTAssertEqual(sent["redirect_uri"], google.redirectURI)
        XCTAssertNil(sent["client_secret"])
    }

    func testAnAnswerForAnotherAttemptIsRefused() async {
        let attempt = google.begin()
        do {
            _ = try await google.refreshToken(from: callback("state=someone-else&code=c"), for: attempt, session: session)
            XCTFail("an answer for another attempt was used")
        } catch {
            XCTAssertEqual(error as? GoogleSignInError, .otherAttempt)
        }
        XCTAssertEqual(FakeTokenServer.requests.count, 0)
    }

    func testADeniedSignInSaysSo() async {
        let attempt = google.begin()
        do {
            _ = try await google.refreshToken(from: callback("state=\(attempt.state)&error=access_denied"), for: attempt, session: session)
            XCTFail("a refused sign-in gave a token")
        } catch {
            XCTAssertEqual(error as? GoogleSignInError, .refused("access_denied"))
        }
        XCTAssertEqual(FakeTokenServer.requests.count, 0)
    }

    func testNoRefreshTokenIsAnError() async {
        FakeTokenServer.answer = Data(#"{"access_token":"a"}"#.utf8)
        let attempt = google.begin()
        do {
            _ = try await google.refreshToken(from: callback("state=\(attempt.state)&code=c"), for: attempt, session: session)
            XCTFail("no refresh token, yet one was returned")
        } catch {
            XCTAssertEqual(error as? GoogleSignInError, .noRefreshToken)
        }
    }

    func testStatusReadsSignInNeeded() throws {
        func status(_ extra: String) throws -> Status {
            try JSONDecoder().decode(Status.self, from: Data("""
                {"remote":"gdrive:Offsite","signed_in":true,\(extra)"items":[],"drives":[],
                 "schedule":{"installed":false},
                 "phone":{"last_backup":0,"last_upload":0,"scope":"","udid":"","connected":false}}
                """.utf8))
        }
        XCTAssertTrue(try status(#""sign_in_needed":true,"#).signInNeeded)
        XCTAssertFalse(try status("").signInNeeded)
    }
}

/// Answers every request with `answer` and keeps the form fields it was sent.
final class FakeTokenServer: URLProtocol {
    nonisolated(unsafe) static var answer = Data()
    nonisolated(unsafe) static var requests: [[String: String]] = []

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        var body = request.httpBody ?? Data()
        if body.isEmpty, let stream = request.httpBodyStream {
            stream.open()
            var buffer = [UInt8](repeating: 0, count: 4096)
            while stream.hasBytesAvailable {
                let read = stream.read(&buffer, maxLength: buffer.count)
                if read <= 0 { break }
                body.append(buffer, count: read)
            }
            stream.close()
        }
        var form = URLComponents()
        form.percentEncodedQuery = String(decoding: body, as: UTF8.self)
        Self.requests.append(Dictionary((form.queryItems ?? []).map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { a, _ in a }))
        let response = HTTPURLResponse(url: request.url!, statusCode: 200, httpVersion: nil, headerFields: ["Content-Type": "application/json"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Self.answer)
        client?.urlProtocolDidFinishLoading(self)
    }

    override func stopLoading() {}
}
