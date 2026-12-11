import Foundation

/// What the engine said when a command failed.
public struct EngineError: LocalizedError, Sendable {
    public let message: String
    public var errorDescription: String? { message }
}

/// Runs the bundled offsite program and decodes its --json output.
/// This is the app's only way of doing anything.
public struct Engine: Sendable {
    public let binary: URL
    public let configPath: String?
    public let environment: [String: String]

    public init(binary: URL, configPath: String? = nil, environment: [String: String] = [:]) {
        self.binary = binary
        self.configPath = configPath
        self.environment = environment
    }

    /// The engine inside the app bundle (Contents/Helpers/offsite).
    public static func bundled() -> Engine {
        if let given = ProcessInfo.processInfo.environment["OFFSITE_ENGINE"] {
            return Engine(binary: URL(fileURLWithPath: given))
        }
        return Engine(binary: Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/offsite"))
    }

    public struct Output: Sendable {
        public let code: Int32
        public let stdout: Data
        public let stderr: String

        /// The engine's own words for what went wrong, without the terminal prefix.
        public var failure: EngineError {
            let lines = stderr.split(whereSeparator: \.isNewline).map(String.init)
            let line = lines.last { $0.hasPrefix("offsite: error: ") } ?? lines.last ?? String(localized: "The engine stopped with code \(code).")
            return EngineError(message: line.replacingOccurrences(of: "offsite: error: ", with: ""))
        }
    }

    /// Run one command to its end. `input` goes to standard input (passwords).
    /// Cancelling the task stops the program.
    public func run(_ arguments: [String], input: String? = nil) async throws -> Output {
        let process = Process()
        process.executableURL = binary
        process.arguments = (configPath.map { ["--config", $0] } ?? []) + arguments
        process.environment = ProcessInfo.processInfo.environment.merging(environment) { _, ours in ours }
        let out = Pipe(), err = Pipe(), stdin = Pipe()
        process.standardOutput = out
        process.standardError = err
        process.standardInput = input == nil ? FileHandle.nullDevice : stdin
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                DispatchQueue.global(qos: .userInitiated).async {
                    do {
                        try process.run()
                    } catch {
                        continuation.resume(throwing: EngineError(message: String(localized: "The Offsite engine could not be started: \(error.localizedDescription)")))
                        return
                    }
                    if let input {
                        stdin.fileHandleForWriting.write(Data(input.utf8))
                        try? stdin.fileHandleForWriting.close()
                    }
                    // Read both streams while it runs, so a long log never blocks it.
                    var errData = Data()
                    let reading = DispatchGroup()
                    reading.enter()
                    DispatchQueue.global().async {
                        errData = err.fileHandleForReading.readDataToEndOfFile()
                        reading.leave()
                    }
                    let outData = out.fileHandleForReading.readDataToEndOfFile()
                    process.waitUntilExit()
                    reading.wait()
                    continuation.resume(returning: Output(code: process.terminationStatus, stdout: outData, stderr: String(decoding: errData, as: UTF8.self)))
                }
            }
        } onCancel: {
            if process.isRunning { process.terminate() }
        }
    }

    /// Run a command that must succeed and decode what it printed.
    public func json<T: Decodable>(_ type: T.Type, _ arguments: [String], input: String? = nil) async throws -> T {
        let output = try await run(arguments + ["--json"], input: input)
        guard output.code == 0 else { throw output.failure }
        return try decode(type, output)
    }

    func decode<T: Decodable>(_ type: T.Type, _ output: Output) throws -> T {
        do {
            return try JSONDecoder().decode(type, from: output.stdout)
        } catch {
            throw EngineError(message: String(localized: "The engine answered in a way this app does not understand (\(error.localizedDescription))."))
        }
    }

    /// Run a command whose answer is not needed beyond "it worked".
    public func ok(_ arguments: [String], input: String? = nil) async throws {
        let output = try await run(arguments + ["--json"], input: input)
        guard output.code == 0 else { throw output.failure }
    }

    // --- the commands the app uses -------------------------------------------

    public func status() async throws -> Status { try await json(Status.self, ["status"]) }

    /// The running sync's progress; only reads a file, so it is cheap to ask often.
    public func progress() async throws -> LiveProgress? { try await json(LiveProgress?.self, ["progress"]) }

    /// A sync that fails for some items still reports every item.
    public func sync(_ name: String? = nil) async throws -> [SyncResult] {
        let output = try await run(["sync"] + (name.map { [$0] } ?? []) + ["--json"])
        if let results = try? JSONDecoder().decode([SyncResult].self, from: output.stdout) { return results }
        throw output.failure
    }

    /// `name`: the item's name; the engine picks one from the path when nil.
    public func addFolder(_ path: String, name: String? = nil, password: String?) async throws -> Added {
        let lock = password == nil ? [] : ["--lock", "--password-stdin"]
        let named = name.map { ["--name", $0] } ?? []
        return try await json(Added.self, ["folder", "add", path] + named + lock, input: password.map { $0 + "\n" })
    }

    /// Backups on Google Drive and the plugged-in drives, set up here or not.
    public func discover() async throws -> Discovered {
        try await json(Discovered.self, ["discover"])
    }

    /// What adding `path` would back up; nothing is registered.
    public func previewFolder(_ path: String) async throws -> Added {
        try await json(Added.self, ["folder", "add", "--dry-run", "--fast", path])
    }

    public func versions(of item: String) async throws -> [Version] {
        try await json([Version].self, ["snapshots", item])
    }
}
