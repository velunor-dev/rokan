// Mock fixtures and doubles shared with RokanTests, which compiles this file by path. Callers own shutdown.
// Held answers must outlast three two-second waits for the question, disconnect and reconnect.
// Use prepare to observe boot. Showcase IDs mirror crates/app/src/backend/mock/showcase.rs.
// ScriptedStub.next requires a nonempty sequence and repeats the last answer. The record closure runs
// under the stub lock, so return async actions from it and await them after unlocking.
// Drain mockOutbound after connecting before comparing input bytes because startup can produce output.
// lockUnseen requires a password. It blocks the main actor until Rust locks and optionally unlocks.
// Model refresh and cleanup remain queued. Exercise the race before the caller suspends.
// Package tests share the main actor, so a two-second wait may get only a few checks. A wait ends after its time and
// a quarter of the checks that an idle main actor would make in it. TimedOut names the wait that ran out, because the
// issue itself is recorded at the test.
// Package tests run without NSApplication's loop, which empties an autorelease pool after each event. EventLoop does it
// for them, or the windows of every test would stay until the process ends. It starts from a timer, because the main
// queue, where the tests run, is not served from inside itself.
// Rust's language is process-wide and boot sets it too. Package tests run concurrently, so isolate the entire
// test in a child process when switching languages or booting in another locale. Exit tests capture only
// Codable values. Serialized app-hosted tests can switch in place. On error, speaking restores the prior
// language on a best-effort basis.
import AppKit
import os
import RokanCore
import RokanKit
import Testing
import UniformTypeIdentifiers

enum MockCall {
    static let agentInstall = "agent_install"
    static let agentUninstall = "agent_uninstall"
    static let agentUpgrade = "agent_upgrade"
    static let allowDesktopUse = "allow_desktop_use"
    static let callArgs = "call_args"
    static let updateAccessKey = "update_access_key"
    static let cancelRestore = "cancel_restore"
    static let changeRoot = "change_root"
    static let commands = "commands"
    static let components = "components"
    static let commitImport = "commit_import"
    static let connection = "connection"
    static let connections = "connections"
    static let deploy = "deploy"
    static let deriveRoot = "derive_root"
    static let desktopSettings = "desktop_settings"
    static let endKept = "end_kept"
    static let exportBackup = "export_backup"
    static let filesList = "files_list"
    static let filesMakeDir = "files_make_dir"
    static let filesRemove = "files_remove"
    static let filesRename = "files_rename"
    static let filesSetMode = "files_set_mode"
    static let importSources = "import_sources"
    static let latency = "latency_call"
    static let inspectBackup = "inspect_backup"
    static let installRoot = "install_root"
    static let lock = "lock"
    static let manage = "manage"
    static let monitorProcesses = "monitor_processes"
    static let monitorSignal = "monitor_signal"
    static let openFiles = "open_files"
    static let openSshTerminal = "open_ssh_terminal"
    static let orphanMatches = "orphan_matches"
    static let previewImport = "preview_import"
    static let recordCommand = "record_command"
    static let recoveryWords = "recovery_words"
    static let removePassword = "remove_password"
    static let resetPassword = "reset_password"
    static let revoke = "revoke"
    static let saveConnection = "save_connection"
    static let saveForward = "save_forward"
    static let deleteForward = "delete_forward"
    static let saveSettings = "save_settings"
    static let secretValues = "secret_values"
    static let setPassword = "set_password"
    static let stageRestore = "stage_restore"
    static let startPin = "start_pin"
    static let testConnection = "test_connection"
    static let trashFile = "trash_file"
}

@MainActor private enum EventLoop {
    static let started: Void = {
        guard !NSApplication.shared.isRunning else { return }
        Timer.scheduledTimer(withTimeInterval: 0, repeats: false) { _ in
            while true { autoreleasepool { _ = RunLoop.current.run(mode: .default, before: .distantFuture) } }
        }
    }()
}

@MainActor struct Fixture {
    struct TimedOut: Error { var at: SourceLocation = #_sourceLocation }
    struct NoConnection: Error {}

    static let populated = MockScenario.populated(connections: 3, groups: 1)
    static let showcase = MockScenario.showcase
    static let large = MockScenario.populated(connections: 5000, groups: 200)

    enum Showcase {
        static let production = id(1, 0)
        static let databases = id(1, 1)
        static let staging = id(1, 2)
        static let hosts = (0..<20).map { id(2, $0) }
        static let total = UInt32(hosts.count)
        static let deployKey = id(3, 0)
        static let spareKey = id(3, 1)
        static let deployments = (0..<3).map { id(4, $0) }
        static let forwards = (0..<8).map { id(5, $0) }

        private static func id(_ kind: Int, _ n: Int) -> String {
            "5c0\(kind)0000-0000-4000-8000-\(String(format: "%012x", n))"
        }
    }

    let app: RokanCore.App
    let bridge: Bridge
    let model: AppModel

    static func make(
        _ scenario: MockScenario,
        locale: String = "en",
        preferredScale: UInt32 = 100,
        settings: String? = nil,
        restored: Bool = false,
        kind: RokanCore.App.Type = RokanCore.App.self,
        prepare: (Fixture) -> Void = { _ in }
    ) async throws -> Fixture {
        _ = EventLoop.started
        let bridge = Bridge()
        let mock = RokanCore.App.mock(scenario: scenario, listener: bridge.listener)
        let app = (restored ? RestoreApp.self : kind).init(unsafeFromHandle: mock.uniffiCloneHandle())
        if restored { app.mockPausedKeys() }
        if let settings { _ = app.mockSettings(json: settings) }
        let model = AppModel(app: app, bridge: bridge)
        let fixture = Fixture(app: app, bridge: bridge, model: model)
        prepare(fixture)
        model.start(system: SystemInfo(locale: locale, preferredScale: preferredScale))
        do {
            try await fixture.waitUntil { model.boot != .starting }
        } catch {
            model.shutdown()
            throw error
        }
        return fixture
    }

    static func watchingContainers() async throws -> (Fixture, Stores) {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        let store = stores.containers
        store.watch(Fixture.Showcase.hosts[0])
        try await fixture.waitUntil { store.snapshot.status == .ready }
        return (fixture, stores)
    }

    static func stores(
        _ scenario: MockScenario, kind: RokanCore.App.Type = RokanCore.App.self, prepare: (Fixture) -> Void = { _ in }
    ) async throws -> (Fixture, Stores) {
        let fixture = try await make(scenario, kind: kind, prepare: prepare)
        return (fixture, Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge))
    }

    static func unlocked(password: String) async throws -> Fixture {
        let fixture = try await make(.locked)
        await fixture.model.unlock(password: password)
        try await fixture.waitUntil { !fixture.model.lock.locked }
        return fixture
    }

    func lockUnseen(unlockWith password: String? = nil) {
        let (app, done) = (app, DispatchSemaphore(value: 0))
        Task.detached {
            await app.lock()
            if let password { await app.unlock(password: password) }
            done.signal()
        }
        done.wait()
    }

    var firstConnectionID: String {
        get async throws {
            let hosts = app.hosts()
            try await hosts.reload()
            guard let id = hosts.rows(offset: 0, limit: 1).rows.first?.id else { throw NoConnection() }
            return id
        }
    }

    func speaking<T>(_ tag: String, _ body: () async throws -> T) async throws -> T {
        let previous = currentLanguage()
        do {
            try await speak(tag)
            let result = try await body()
            try await speak(previous)
            return result
        } catch {
            try? await speak(previous)
            throw error
        }
    }

    private func speak(_ tag: String) async throws {
        try await model.settings.setLanguage(.tag(tag: tag))
        try await waitUntil { Labels.shared.language == tag }
    }

    static func poll(
        until deadline: ContinuousClock.Instant, _ condition: @MainActor () -> Bool,
        pause: @MainActor () async throws -> Void = { try await Task.sleep(for: .milliseconds(5)) }
    ) async rethrows -> Bool {
        var checks = (deadline - .now) / .milliseconds(20)
        while !condition() {
            guard ContinuousClock.now < deadline || checks > 0 else { return false }
            checks -= 1
            try await pause()
        }
        return true
    }

    func holdNext(_ call: String) throws -> UInt32 {
        let entered = app.mockCalls(call: call)
        try #require(app.mockHold(call: call))
        return entered
    }

    static func waitUntil(
        seconds: Int = 2, at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool
    ) async throws {
        let ready = try await poll(until: .now + .seconds(seconds), condition)
        if !ready { throw TimedOut(at: at) }
    }

    func waitUntil(seconds: Int = 2, at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool) async throws {
        try await Self.waitUntil(seconds: seconds, at: at, condition)
    }
}

@MainActor func eventually(
    within limit: Duration = .seconds(2), _ condition: @MainActor () -> Bool
) async -> Bool {
    _ = await Fixture.poll(until: .now + limit, condition) {
        try? await Task.sleep(for: .milliseconds(5))
    }
    return condition()
}

@MainActor class HeldResponse {
    private var holding = false
    private(set) var waiting = false

    func hold() {
        holding = true
    }

    func release() {
        waiting = false
    }

    func waitIfHeld() async -> Bool {
        guard holding else { return true }
        holding = false
        waiting = true
        let released = await eventually(within: .seconds(8)) { !self.waiting }
        #expect(released, "Timed out waiting for the held response to be released")
        return released
    }
}

@MainActor final class PickerDouble: HeldResponse, FilePicker {
    var answer: String?
    var many: [String] = []
    private(set) var asked: [(directory: Bool, types: [UTType], showHidden: Bool)] = []
    private(set) var askedMany = 0

    init(_ answer: String?) {
        self.answer = answer
    }

    func pick(directory: Bool, types: [UTType], showHidden: Bool) async -> String? {
        asked.append((directory, types, showHidden))
        guard await waitIfHeld() else { return nil }
        return answer
    }

    func pickMany() async -> [String] {
        askedMany += 1
        guard await waitIfHeld() else { return [] }
        return many
    }
}

@MainActor final class PathDouble: HeldResponse, PathSaver {
    var answer: String?
    private(set) var asked: [(name: String, ext: String)] = []
    var redact = true

    func chooseLog(suggestedName: String) async -> (path: String, redact: Bool)? {
        guard let path = await choose(suggestedName: suggestedName, ext: "log") else { return nil }
        return (path, redact)
    }

    init(_ answer: String?) {
        self.answer = answer
    }

    func choose(suggestedName: String, ext: String) async -> String? {
        asked.append((suggestedName, ext))
        guard await waitIfHeld() else { return nil }
        return answer
    }
}

@MainActor final class SaverDouble: HeldResponse, FileSaver {
    struct Failed: Error {}

    private(set) var saved: [(name: String, text: String)] = []
    var failing = false

    func save(suggestedName: String, text: String) async throws -> Bool {
        saved.append((suggestedName, text))
        guard await waitIfHeld() else { return false }
        if failing { throw Failed() }
        return true
    }
}

@MainActor final class AnsweringConfirmer: HeldResponse, Confirmer {
    var answer: Bool
    var answers: [RokanKit.Answer] = []
    private(set) var asked: [RokanKit.Confirmation] = []

    init(_ answer: Bool) {
        self.answer = answer
    }

    func ask(_ confirmation: RokanKit.Confirmation) async -> RokanKit.Answer {
        asked.append(confirmation)
        guard await waitIfHeld() else { return .cancel }
        return answers.isEmpty ? (answer ? .action : .cancel) : answers.removeFirst()
    }
}

@MainActor final class RecordingOpener: URLOpener {
    var result = true
    private(set) var opened: [URL] = []

    func open(_ url: URL) -> Bool {
        opened.append(url)
        return result
    }
}

@MainActor final class RecordingRevealer: Revealer {
    private(set) var revealed: [String] = []

    func reveal(_ path: String) {
        revealed.append(path)
    }
}

extension SystemPasteboard {
    init(name: NSPasteboard.Name) { self.init(name: name) { _ in } }
}

@MainActor final class RecordingPasteboard: RokanKit.Pasteboard {
    private(set) var copied: [String] = []
    var report: (Bool) -> Void = { _ in }

    func copy(_ text: String) {
        copied.append(text)
        report(true)
    }

    func copyLocal(_ text: String) -> @MainActor () -> Void {
        copy(text)
        let count = copied.count
        return { if self.copied.count == count { self.copied.removeLast() } }
    }
}

@MainActor final class RecordingEditor: EditorOpener {
    var answer = true
    private(set) var opened: [(path: String, app: String)] = []

    func open(_ path: String, with app: String) async -> Bool {
        opened.append((path, app))
        return answer
    }
}

class ScriptedStub<Answers> {
    private let lock = NSLock()
    private var answers: Answers
    private var recorded: [String] = []

    init(_ answers: Answers) {
        self.answers = answers
    }

    var calls: [String] { lock.withLock { recorded } }

    func script(_ change: (inout Answers) -> Void) {
        lock.withLock { change(&answers) }
    }

    func forget() {
        lock.withLock { recorded = [] }
    }

    func count(_ prefix: String) -> Int {
        calls.filter { $0.hasPrefix(prefix) }.count
    }

    func record<T>(_ call: String, _ answer: (inout Answers) -> T) -> T {
        lock.withLock {
            recorded.append(call)
            return answer(&answers)
        }
    }

    static func next<T>(_ list: inout [T]) -> T {
        list.count > 1 ? list.removeFirst() : list[0]
    }
}

@MainActor struct ManualBridge {
    let bridge: Bridge
    private let queue: OSAllocatedUnfairLock<[@Sendable () -> Void]>

    init() {
        let queue = OSAllocatedUnfairLock<[@Sendable () -> Void]>(initialState: [])
        self.queue = queue
        bridge = Bridge(schedule: { block in queue.withLock { $0.append(block) } })
    }

    func notify(_ model: ModelId) {
        bridge.listener.changed(model: model)
        queue.withLock { blocks in defer { blocks = [] }; return blocks }.forEach { $0() }
    }
}

final class RestoreApp: RokanCore.App, @unchecked Sendable {
    let record = OSAllocatedUnfairLock<RestoreRecord?>(initialState: nil)
    override func restoreRecord() -> RestoreRecord? { record.withLock { $0 } }
    override func dismissRestoreRecord() throws { record.withLock { $0 = nil } }
}

struct StubPanels {
    private var panels: [(String, String?)] = []
    var target: String? { panels.last?.1 }

    mutating func mount(_ owner: String, _ connection: String?) {
        remove(owner)
        panels.append((owner, connection))
    }

    mutating func change(_ owner: String, _ connection: String?) {
        if let index = panels.firstIndex(where: { $0.0 == owner }) { panels[index].1 = connection }
    }

    mutating func remove(_ owner: String) {
        panels.removeAll { $0.0 == owner }
    }

    func owns(_ owner: String) -> Bool {
        panels.contains { $0.0 == owner && $0.1 == target }
    }
}

extension ProcessesStore {
    var allRows: [ProcessRow] { Array(rows.prefix(rows.count)) }
}

extension TransfersStore {
    var allRows: [TransferRow] {
        let rows = pages(nil)
        return Array(rows.prefix(rows.count))
    }

    func rows(_ list: TransferList) -> [TransferRow] {
        let rows = pages(list)
        return Array(rows.prefix(rows.count))
    }
}

extension SessionView {
    static func sample(
        _ id: String, _ target: SessionTarget = .ssh(connection: "c", name: "web"), _ status: SessionStatus = .connected, receiving: Bool = false
    ) -> SessionView {
        SessionView(
            id: id, generation: 1, epoch: 0, title: id, name: id, address: id, target: target, endpoint: nil, encoding: nil, status: status,
            statusText: nil, dot: .quiet, notice: nil, hostKey: nil, canReconnect: false, interrupted: false, cwd: nil, receiving: receiving,
            keeping: false, keepNotice: nil, endFailure: nil, container: nil
        )
    }
}
