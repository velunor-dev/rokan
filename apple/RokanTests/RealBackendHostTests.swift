// Real-backend tests against the OpenSSH containers from scripts/e2e.sh. Serialize access to the shared
// containers and sshd log. Use an isolated home, memory keystore and only the fixture identity by path.
// Type into the active terminal and read background tabs from core frames because their views may not draw.
// Compute expected output remotely to distinguish it from echo. Split sshd logs on any newline for Swift's
// CRLF handling. Disable monitoring during keepalive checks because collector traffic resets the timer.
@testable import Rokan
import AppKit
import CryptoKit
import RokanCore
import RokanKit
import RokanTerminal
import Testing
import rokan_appFFI

@MainActor @Suite(.serialized, .enabled(if: ProcessInfo.processInfo.environment["ROKAN_E2E_PORT"] != nil))
struct RealBackendHostTests {
    private struct TimedOut: Error {}

    @MainActor private struct Scene {
        let root: URL
        let app: RokanCore.App
        let bridge: Bridge
        let model: AppModel
        let stores: Stores
        let delegate: AppDelegate
        let window: NSWindow

        func close() {
            stores.sessions.snapshot.tabs.forEach { stores.sessions.closeTab(tab: $0.id) }
            stores.prompts.cancelAll()
            model.shutdown()
            try? FileManager.default.removeItem(at: root)
        }
    }

    private func variable(_ name: String) throws -> String {
        try #require(ProcessInfo.processInfo.environment[name], "\(name) is not set; run scripts/e2e.sh --run apple/scripts/e2e.sh")
    }

    @discardableResult private func until<T>(_ what: String, seconds: Double = 20, _ value: @MainActor () -> T?) async throws -> T {
        let deadline = ContinuousClock.now + .seconds(seconds)
        while true {
            if let value = value() { return value }
            guard ContinuousClock.now < deadline else {
                Issue.record("timed out waiting for \(what)")
                throw TimedOut()
            }
            try await Task.sleep(for: .milliseconds(20))
        }
    }

    private func present() async throws -> Scene {
        let root = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-e2e-\(UUID().uuidString)")
        let home = root.appendingPathComponent("home")
        try FileManager.default.createDirectory(at: home.appendingPathComponent(".ssh"), withIntermediateDirectories: true)
        let bridge = Bridge()
        let app = RokanCore.App.isolated(dataDir: root.appendingPathComponent("data").path, home: home.path, agents: "", listener: bridge.listener)
        let model = AppModel(app: app, bridge: bridge)
        model.start(system: SystemInfo(locale: "en", preferredScale: 100))
        let stores = Stores(app: app, model: model, bridge: bridge)
        let delegate = AppDelegate()
        delegate.present(model, stores: stores, saveFrame: false, reduceMotion: { false })
        let scene = Scene(
            root: root, app: app, bridge: bridge, model: model, stores: stores, delegate: delegate,
            window: try #require(delegate.windowController?.window)
        )
        try await until("the welcome page") { model.screen == .welcome ? true : nil }
        model.finishWelcome()
        try await until("the shell") { model.screen == .shell ? true : nil }
        return scene
    }

    private func host(_ alias: String, name: String, port: String? = nil, jump: String? = nil) throws -> String {
        var lines = ["Host \(alias)", "HostName \(name)", "User key", "IdentitiesOnly yes", "IdentityFile \(try variable("ROKAN_E2E_USER_KEY"))"]
        if let port { lines.append("Port \(port)") }
        if let jump { lines.append("ProxyJump \(jump)") }
        return lines.joined(separator: "\n  ") + "\n"
    }

    private func importHosts(_ scene: Scene, config: String) async throws -> [String: String] {
        try config.write(to: scene.root.appendingPathComponent("home/.ssh/config"), atomically: true, encoding: .utf8)
        let importer = scene.stores.importer
        try await importer.begin().get()
        try await importer.read(kind: .sshConfig, path: nil).get()
        #expect(importer.snapshot.step == .preview)
        importer.snapshot.keys.forEach { importer.setKeyImport(index: $0.index, import: true) }
        await importer.commit(target: .keep, using: AnsweringConfirmer(false)) { true }
        #expect(importer.error == nil && importer.snapshot.step == .done)
        importer.close()
        try await scene.stores.hosts.reload().get()
        let rows = scene.app.hosts().rows(offset: 0, limit: 10).rows
        return Dictionary(uniqueKeysWithValues: rows.map { ($0.name, $0.id) })
    }

    private func open(_ scene: Scene, _ connection: String) async throws -> String {
        guard case .connected(let tab) = await scene.stores.hosts.open(id: connection, editor: scene.stores.editor) else {
            Issue.record("opening \(connection) did not connect")
            throw TimedOut()
        }
        return try #require(scene.stores.sessions.snapshot.tabs.first { $0.id == tab }?.focused)
    }

    private func fingerprint(_ variable: String) throws -> String {
        let fields = try self.variable(variable).split(separator: " ")
        let blob = try #require(fields.count > 1 ? Data(base64Encoded: String(fields[1])) : nil)
        return "SHA256:" + Data(SHA256.hash(data: blob)).base64EncodedString().replacingOccurrences(of: "=", with: "")
    }

    private func trust(_ scene: Scene, _ expected: String) async throws {
        let prompts = scene.stores.prompts
        let prompt = try await until("a host key prompt") { prompts.snapshot.pending.first }
        guard case .hostKey(_, _, _, let fingerprint) = prompt.kind else {
            Issue.record("expected a host key prompt, got \(prompt.kind)")
            throw TimedOut()
        }
        #expect(fingerprint == expected)
        prompts.answerHostKey(id: prompt.id, accept: true)
        try await until("the host key prompt to close") { prompts.snapshot.pending.contains { $0.id == prompt.id } ? nil : true }
    }

    private func password(_ scene: Scene) async throws -> UInt64 {
        let prompt = try await until("a password prompt") { scene.stores.prompts.snapshot.pending.first }
        guard case .password = prompt.kind else {
            Issue.record("expected a password prompt, got \(prompt.kind)")
            throw TimedOut()
        }
        return prompt.id
    }

    private func status(_ scene: Scene, _ session: String) -> SessionStatus? {
        scene.stores.sessions.snapshot.sessions.first { $0.id == session }?.status
    }

    private func connected(_ scene: Scene, _ session: String) async throws {
        try await until("\(session) to connect", seconds: 30) { status(scene, session) == .connected ? true : nil }
    }

    private func view(in view: NSView, session: String) -> TerminalView? {
        if let terminal = view as? TerminalView, terminal.sessionID == session { return terminal }
        return view.subviews.lazy.compactMap { self.view(in: $0, session: session) }.first
    }

    private func type(_ scene: Scene, _ session: String, _ text: String) async throws {
        let sessions = scene.stores.sessions
        let tab = try #require(sessions.snapshot.tabs.first { $0.leaves.contains(session) })
        if sessions.snapshot.active != tab.id { sessions.selectTab(tab: tab.id) }
        scene.model.page = .terminal
        let terminal = try await until("the terminal view of \(session)") { view(in: scene.window.contentView!, session: session) }
        terminal.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
    }

    private func frame<R>(_ scene: Scene, _ session: String, _ body: (RokanFrame) -> R) -> R? {
        TerminalHandle(sessions: scene.app.sessions(), session: session)?.withFrame { body($0.pointee) }
    }

    private func screen(_ scene: Scene, _ session: String) -> String {
        frame(scene, session) { frame in
            let cols = Int(frame.cols)
            return (0..<Int(frame.rows)).map { row in
                String(String.UnicodeScalarView((0..<cols).map { Unicode.Scalar(max(frame.cells[row * cols + $0].ch, 32)) ?? " " }))
            }.joined(separator: "\n")
        } ?? ""
    }

    private func generation(_ scene: Scene, _ session: String) -> UInt64 {
        frame(scene, session) { $0.generation } ?? 0
    }

    private func run(_ scene: Scene, _ session: String, _ command: String, shows expected: String, seconds: Double = 20) async throws {
        try await type(scene, session, command + "\r")
        try await until("\(expected) in \(session)", seconds: seconds) { screen(scene, session).contains(expected) ? true : nil }
    }

    private func connection(_ scene: Scene, _ session: String, tag: String) async throws -> String {
        try await type(scene, session, "echo \(tag)=$SSH_CONNECTION\r")
        return try await until("$SSH_CONNECTION in \(session)") {
            screen(scene, session).firstMatch(of: try! Regex("\(tag)=([0-9.]+ [0-9]+ [0-9.]+ [0-9]+)")).map { String($0.output[1].substring!) }
        }
    }

    private func log(since start: Date) async throws -> [(time: Date, line: String)] {
        let output = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-e2e-log-\(UUID().uuidString)")
        FileManager.default.createFile(atPath: output.path, contents: nil)
        defer { try? FileManager.default.removeItem(at: output) }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: try variable("ROKAN_E2E_DOCKER"))
        process.arguments = ["logs", "-t", try variable("ROKAN_E2E_CONTAINER")]
        let handle = try FileHandle(forWritingTo: output)
        process.standardOutput = handle
        process.standardError = handle
        try process.run()
        do {
            try await until("docker logs", seconds: 10) { process.isRunning ? nil : true }
        } catch {
            process.terminate()
            throw error
        }
        try handle.close()
        #expect(process.terminationStatus == 0)
        let stamp = ISO8601DateFormatter()
        return String(decoding: try Data(contentsOf: output), as: UTF8.self).split(whereSeparator: \.isNewline).compactMap { line in
            guard line.count > 19, let time = stamp.date(from: String(line.prefix(19)) + "Z"), time >= start.addingTimeInterval(-1) else { return nil }
            return (time, String(line))
        }
    }

    @Test func importConnectThroughJumpAndType() async throws {
        let scene = try await present()
        defer { scene.close() }
        let config = try host("jump", name: "127.0.0.1", port: try variable("ROKAN_E2E_PORT"))
            + host("target", name: try variable("ROKAN_E2E_TARGET_NAME"), jump: "jump")
        let hosts = try await importHosts(scene, config: config)
        #expect(hosts["jump"] != nil)
        let session = try await open(scene, try #require(hosts["target"]))
        try await trust(scene, try fingerprint("ROKAN_E2E_HOST_KEY"))
        try await trust(scene, try fingerprint("ROKAN_E2E_TARGET_HOST_KEY"))
        try await connected(scene, session)
        try await run(scene, session, "echo rokan-$((40+2))", shows: "rokan-42")
        let sessions = scene.stores.sessions
        sessions.closeTab(tab: try #require(sessions.snapshot.active))
        try await until("the session to close") { sessions.snapshot.sessions.isEmpty ? true : nil }
    }

    @Test func wrongPasswordThenReconnect() async throws {
        let scene = try await present()
        defer { scene.close() }
        let (editor, prompts) = (scene.stores.editor, scene.stores.prompts)
        try await editor.open(id: nil, group: nil).get()
        editor.setText(field: .name, value: "pw")
        editor.setText(field: .host, value: "127.0.0.1")
        editor.setText(field: .port, value: try variable("ROKAN_E2E_PORT"))
        editor.setText(field: .user, value: "pw")
        editor.setAuth(auth: [.password])
        let connection = try await editor.save().get()
        editor.close()
        let session = try await open(scene, connection)
        try await trust(scene, try fingerprint("ROKAN_E2E_HOST_KEY"))
        let first = try await password(scene)
        prompts.answerPassword(id: first, password: "not-the-password")
        try await until("the authentication failure") { () -> Bool? in
            if case .failed = status(scene, session) { return true }
            return nil
        }
        #expect(scene.stores.sessions.reconnect(session: session) == nil)
        let second = try await password(scene)
        #expect(second != first)
        prompts.answerPassword(id: second, password: "rokan-test-pw")
        try await connected(scene, session)
    }

    @Test func floodKeepsSiblingAndKeepalive() async throws {
        let start = Date()
        let scene = try await present()
        defer { scene.close() }
        try await scene.stores.monitor.setEnabled(false)
        let hosts = try await importHosts(scene, config: try host("jump", name: "127.0.0.1", port: try variable("ROKAN_E2E_PORT")))
        let a = try await open(scene, try #require(hosts["jump"]))
        try await trust(scene, try fingerprint("ROKAN_E2E_HOST_KEY"))
        try await connected(scene, a)
        let b = try #require(scene.stores.sessions.duplicate(session: a))
        try await connected(scene, b)
        let shared = try await connection(scene, a, tag: "c1")
        #expect(try await connection(scene, b, tag: "c1") == shared)

        try await type(scene, a, "yes rokan\r")
        var flooded = generation(scene, a)
        for i in 1...20 {
            let tick = ContinuousClock.now
            try await run(scene, b, "echo k$((\(i)*7))", shows: "k\(i * 7)", seconds: 2)
            try await Task.sleep(until: tick + .seconds(1), clock: .continuous)
            let now = generation(scene, a)
            #expect(now > flooded, "the flooded session stopped drawing at second \(i)")
            flooded = now
        }

        try await type(scene, a, "\u{03}")
        var (last, still) = (generation(scene, a), ContinuousClock.now)
        try await until("the flood to stop", seconds: 30) { () -> Bool? in
            let now = generation(scene, a)
            if now != last { (last, still) = (now, ContinuousClock.now) }
            return ContinuousClock.now - still >= .seconds(2) ? true : nil
        }
        let quiet = Date()
        for _ in 0..<40 {
            try await Task.sleep(for: .seconds(1))
            #expect(status(scene, a) == .connected && status(scene, b) == .connected)
        }
        let resumed = Date()

        #expect(try await connection(scene, a, tag: "c2") == shared)
        #expect(try await connection(scene, b, tag: "c2") == shared)
        try await run(scene, a, "echo done-$((1+1))", shows: "done-2")
        let lines = try await log(since: start)
        let accepted = lines.filter { $0.line.contains("Accepted publickey for key") }
        #expect(accepted.count == 1, "\(lines.count) log lines since the start, accepted: \(accepted.map(\.line))")
        let keepalives = lines.filter { $0.line.contains("rtype keepalive@openssh.com") && $0.time >= quiet && $0.time <= resumed }
        #expect(keepalives.count >= 2, "sshd logged \(keepalives.count) keepalives in the quiet 40 s")
    }
}
