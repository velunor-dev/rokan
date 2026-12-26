// Tests for key management, trusted hosts, deployment against the mock backend.
// A FIFO holds imports across edits and sheet changes. Deploying can switch a connection to key authentication,
// so deletion fixtures must release that reference before testing the handling of deployment records.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

final class RecordingKeys: KeysProtocol, @unchecked Sendable {
    struct Imported: Equatable {
        let name: String
        let text: String
        let passphrase: String?
    }

    struct Deployed: Equatable {
        let key: String
        let connection: String
        let target: String
    }

    struct Acted: Equatable {
        let deployment: String
        let action: DeploymentAction
    }

    private let real: any KeysProtocol
    private let lock = NSLock()
    private var reloadCount = 0
    private var imported: [Imported] = []
    private var deployed: [Deployed] = []
    private var acted: [Acted] = []

    init(_ real: any KeysProtocol) {
        self.real = real
    }

    var reloads: Int { lock.withLock { reloadCount } }
    var imports: [Imported] { lock.withLock { imported } }
    var deploys: [Deployed] { lock.withLock { deployed } }
    var actions: [Acted] { lock.withLock { acted } }

    func delete(id: String, keep: [String]) async throws { try await real.delete(id: id, keep: keep) }
    func revoke(connection: String, deployment: String, manual: Bool) async throws {
        try await real.revoke(connection: connection, deployment: deployment, manual: manual)
    }

    func deploymentAction(deployment: String, action: DeploymentAction) async throws {
        lock.withLock { acted.append(Acted(deployment: deployment, action: action)) }
        try await real.deploymentAction(deployment: deployment, action: action)
    }
    func generate(name: String) async throws -> String { try await real.generate(name: name) }
    func rename(id: String, name: String) async throws { try await real.rename(id: id, name: name) }
    func removeKnownHost(host: String, port: UInt16, fingerprint: String) async throws {
        try await real.removeKnownHost(host: host, port: port, fingerprint: fingerprint)
    }
    func select(id: String) { real.select(id: id) }
    func state() -> KeysSnapshot { real.state() }

    func reload() async throws {
        lock.withLock { reloadCount += 1 }
        try await real.reload()
    }

    func `import`(name: String, text: String, passphrase: String?) async throws {
        lock.withLock { imported.append(Imported(name: name, text: text, passphrase: passphrase)) }
        try await real.import(name: name, text: text, passphrase: passphrase)
    }

    func deploy(key: String, connection: String, target: String) async throws {
        lock.withLock { deployed.append(Deployed(key: key, connection: connection, target: target)) }
        try await real.deploy(key: key, connection: connection, target: target)
    }


    private var rootActions: [String] = []
    var rootCalls: [String] { lock.withLock { rootActions } }

    func changeRootStart(password: String?) async throws -> RecoveryKey { try await real.changeRootStart(password: password) }

    func changeRootConfirm() async throws -> RootChangeOutcome {
        lock.withLock { rootActions.append("changeRootConfirm") }
        return try await real.changeRootConfirm()
    }

    func changeRootCancel() {
        lock.withLock { rootActions.append("changeRootCancel") }
        real.changeRootCancel()
    }
}

@MainActor struct KeysTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let store: KeysStore
        let recording: RecordingKeys
        let picker: PickerDouble
        let pasteboard: RecordingPasteboard
        let confirmer: AnsweringConfirmer

        func entered() async -> KeysModel {
            let m = KeysModel(
                keys: store, app: fixture.model, picker: picker, pasteboard: pasteboard, confirmer: confirmer
            )
            await m.enter()
            return m
        }
    }

    private let deployKey = Fixture.Showcase.deployKey
    private let spareKey = Fixture.Showcase.spareKey

    private func scene() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let recording = RecordingKeys(fixture.app.keys())
        let store = KeysStore(keys: recording, bridge: fixture.bridge)
        try await fixture.waitUntil { store.snapshot.keys.count == 2 }
        return Scene(
            fixture: fixture, stores: stores, store: store, recording: recording, picker: PickerDouble(nil),
            pasteboard: RecordingPasteboard(), confirmer: AnsweringConfirmer(true)
        )
    }

    @Test func reloadOnEnter() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        _ = await s.entered()
        #expect(s.recording.reloads == 1)

        let editor = s.stores.editor
        try await editor.open(id: nil, group: nil).get()
        editor.setText(field: .host, value: "10.9.9.9")
        editor.setText(field: .user, value: "root")
        editor.setAuth(auth: [.agent])
        let id = try await editor.save().get()

        let hosting = NSHostingView(
            rootView: KeysSection()
                .environment(WindowState())
                .environment(s.fixture.model)
                .environment(s.fixture.model.settings)
                .environment(s.store)
                .environment(\.filePicker, s.picker)
                .environment(\.pasteboard, s.pasteboard)
                .environment(\.confirmer, s.confirmer)
        )
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 480), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer {
            window.contentView = nil
            window.close()
        }
        try await s.fixture.waitUntil {
            hosting.layoutSubtreeIfNeeded()
            return s.recording.reloads == 2 && s.store.snapshot.targets.contains { $0.connection == id }
        }
    }

    @Test func keySelectionFitsBesideTheSettingsSidebar() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let state = WindowState()
        let hosting = NSHostingController(rootView: KeysSection().environment(state)
            .environment(s.fixture.model).environment(s.fixture.model.settings).environment(s.store)
            .environment(\.filePicker, s.picker).environment(\.pasteboard, s.pasteboard).environment(\.confirmer, s.confirmer))
        let width = 1440 - CGFloat(s.fixture.model.settings.theme.metrics.sidebarWidth)
        let first = try #require(s.store.snapshot.keys.first)
        s.store.select(id: first.id)
        let size = hosting.sizeThatFits(in: CGSize(width: width, height: 832))
        #expect(size.width <= width)
    }

    @Test func trustedHostTabFollowsTheLoadedRows() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        AX.enable(true)
        defer { AX.enable(false) }
        let (hosting, window) = keysWindow(s, tab: .knownHosts)
        defer { window.contentView = nil; window.close() }
        func count(_ n: Int) -> Bool {
            guard let tab = AX.find("keys-tab-known-hosts", in: window) else { return false }
            return AX.name(tab) == L("ui-known-hosts") && AX.value(tab) == String(n)
        }
        try await s.fixture.waitUntil(laying: hosting) { count(2) }
        let first = try #require(s.store.snapshot.knownHosts.first)
        #expect(AX.find(KeysModel.identifier(first), in: window) != nil)
        try await s.store.removeKnownHost(first).get()
        try await s.fixture.waitUntil(laying: hosting) { count(1) }
    }

    @Test func narrowTablesHideColumnsLowestPriorityFirst() {
        let widths: [(id: String, width: CGFloat)] = [("name", 100), ("kind", 50), ("created", 50), ("actions", 40)]
        let fit = { (width: CGFloat) in fitting(widths, hiding: ["created", "kind"], in: width, gap: 10) }
        #expect(fit(270) == ["name", "kind", "created", "actions"])
        #expect(fit(269) == ["name", "kind", "actions"])
        #expect(fit(209) == ["name", "actions"])
        #expect(fit(10) == ["name", "actions"])
    }

    @Test func listsKeys() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let rows = m.keys.snapshot.keys
        #expect(rows.map(KeysModel.identifier) == ["key-\(deployKey)", "key-\(spareKey)"])
        #expect(rows.map(\.name) == ["deploy", "spare"])
        #expect(rows.allSatisfy { !$0.algorithm.isEmpty && !$0.fingerprint.isEmpty })
        let deploy = rows[0]
        #expect(!deploy.usedBy.isEmpty)
        #expect(KeysModel.usedBy(deploy.usedBy) == deploy.usedBy.joined(separator: ", "))
        #expect(KeysModel.usedBy(rows[1].usedBy) == L("ui-key-unused"))
        #expect(rows[1].deployed == 0)
        #expect(rows[1].state == L("ui-key-unused"))
    }

    @Test func rowStatesSayHowTheKeyStands() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let deploy = try #require(m.snapshot.keys.first { $0.id == deployKey })
        #expect(deploy.state == L("ui-key-state-deployed") && deploy.stateTone == .normal)
        m.open(.generate)
        m.name = "new"
        await m.confirm()
        let created = try #require(m.snapshot.keys.first { $0.name == "new" })
        #expect(created.state == L("ui-key-unused") && created.stateTone == .muted)
        #expect(m.snapshot.records.contains { $0.key == created.id })
        #expect(m.records(of: created.id).allSatisfy { $0.key == created.id })
    }

    @Test func removeKnownHostAsksFirst() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let hosts = m.snapshot.knownHosts
        let row = try #require(hosts.first)
        #expect(KnownHostsList.matches(row, query: row.fingerprint))
        #expect(!KnownHostsList.matches(row, query: "absent-string"))
        s.confirmer.answer = false
        await m.removeKnownHost(row)
        #expect(m.snapshot.knownHosts == hosts)
        #expect(s.confirmer.asked.last?.identifier == "known-host-remove")
        s.confirmer.answer = true
        await m.removeKnownHost(row)
        #expect(m.snapshot.knownHosts.count == hosts.count - 1)
        #expect(!m.snapshot.knownHosts.contains(row))
        #expect(m.error(.removeHost(KeysModel.identifier(row))) == nil)
    }

    @Test func generate() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.open(.generate)
        #expect(m.sheet == .generate)
        m.name = "1"
        await m.confirm()
        let keys = s.store.snapshot.keys
        #expect(keys.count == 3)
        #expect(keys.contains { $0.name == "1" })
        #expect(m.sheet == nil)
        #expect(m.failure == nil)
    }

    @Test func importFromFile() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-keys-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("id_test")
        let content = "mock key \(UUID().uuidString)\n"
        try content.write(to: file, atomically: true, encoding: .utf8)

        let m = await s.entered()
        m.open(.importKey)
        m.passphrase.value = "9"
        m.cancel()
        #expect(m.passphrase.value.isEmpty)
        #expect(m.sheet == nil)

        m.open(.importKey)
        await m.confirm()
        #expect(s.recording.imports.isEmpty)
        s.picker.answer = file.path
        await m.chooseFile()
        #expect(s.picker.asked.last?.directory == false)
        #expect(m.file == file.path)
        m.name = "2"
        m.passphrase.value = "3"
        await m.confirm()
        #expect(s.recording.imports == [RecordingKeys.Imported(name: "2", text: content, passphrase: "3")])
        #expect(s.store.snapshot.keys.contains { $0.name == "2" })
        #expect(m.keyText.value.isEmpty)
        #expect(m.passphrase.value.isEmpty)
        #expect(m.sheet == nil)
        #expect(m.failure == nil)
    }

    @Test func copyPublicKey() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(spareKey)
        let key = try #require(s.store.snapshot.selected?.publicKey)
        m.copy()
        #expect(s.pasteboard.copied == [key])
    }

    @Test func copyCheckmarkBelongsToItsKey() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let clock = ManualClock()
        let m = await s.entered()
        struct Content: View {
            let model: KeysModel
            var body: some View {
                if let key = model.snapshot.selected { KeyDetailView(model: model, key: key) }
            }
        }
        let hosting = NSHostingView(rootView: Content(model: m).environment(s.fixture.model.settings).environment(\.clock, clock))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 480), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        defer {
            window.contentView = nil
            window.close()
        }
        AX.enable(true)
        defer { AX.enable(false) }
        let ok = s.fixture.model.settings.theme.nsColor(.statusOk)
        let checkmark = { hosting.draws(ok) }
        let toasts = Toasts()
        s.pasteboard.report = { toasts.copied($0) }
        m.select(spareKey)
        try await s.fixture.waitUntil { !checkmark() }
        m.select(deployKey)
        _ = checkmark()
        AX.press(try #require(AX.find("key-copy", in: window)))
        try await s.fixture.waitUntil { checkmark() && clock.waiting == 1 }
        #expect(m.copied.id == deployKey)
        clock.advance(by: .milliseconds(600))
        m.select(spareKey)
        try await s.fixture.waitUntil { !checkmark() }
        #expect(m.copied.id != spareKey)
        m.select(deployKey)
        try await s.fixture.waitUntil { checkmark() }
        clock.advance(by: .milliseconds(599))
        await Task.yield()
        #expect(m.copied.id == deployKey)
        clock.advance(by: .milliseconds(1))
        try await s.fixture.waitUntil { m.copied.id == nil && !checkmark() }
    }

    @Test func deployToTarget() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(spareKey)
        #expect(s.store.snapshot.selected?.deployments.isEmpty == true)
        #expect(!m.canDeploy)
        let first = try #require(s.store.snapshot.targets.first)
        let choice = try #require(m.targetChoices.first)
        #expect(choice.title == "\(first.name) · \(first.target)")
        #expect(choice.identifier == "key-deploy-target-\(first.connection)")
        m.pickTarget(choice.value)
        #expect(m.canDeploy)
        await m.deploy()
        #expect(s.recording.deploys == [RecordingKeys.Deployed(key: spareKey, connection: first.connection, target: first.target)])
        let rows = try #require(s.store.snapshot.selected?.deployments)
        #expect(rows.count == 1)
        #expect(rows.first?.connection == first.connection)
        #expect(rows.first?.status.outcome == .done)
        #expect(m.failure == nil)
    }

    @Test func staleTargetSendsNothing() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(spareKey)
        let first = try #require(s.store.snapshot.targets.first)
        m.pickTarget(KeysModel.value(first))
        #expect(m.chosenTarget == first)

        try await s.stores.editor.open(id: first.connection, group: nil).get()
        s.stores.editor.setText(field: .user, value: "changed")
        _ = try await s.stores.editor.save().get()
        await m.enter()
        #expect(s.store.snapshot.targets.contains { $0.connection == first.connection && $0.target != first.target })
        #expect(m.chosenTarget == nil)
        #expect(!m.canDeploy)
        await m.deploy()
        #expect(s.recording.deploys.isEmpty)

        let second = try #require(s.store.snapshot.targets.first { $0.connection == first.connection })
        m.pickTarget(KeysModel.value(second))
        #expect(m.canDeploy)
        try await s.stores.hosts.delete(ids: [second.connection], keep: []).get()
        await m.enter()
        #expect(m.chosenTarget == nil)
        await m.deploy()
        #expect(s.recording.deploys.isEmpty)
    }

    @Test func oversizedFileImportsNothing() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-keys-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let file = directory.appendingPathComponent("id_large")
        try Data(repeating: 0x61, count: KeysModel.keyFileLimit + 1).write(to: file)

        let m = await s.entered()
        m.open(.importKey)
        s.picker.answer = file.path
        await m.chooseFile()
        m.passphrase.value = "3"
        await m.confirm()
        #expect(m.error(.importKey) == L("ui-key-file-too-large"))
        #expect(s.recording.imports.isEmpty)
        #expect(m.keyText.value.isEmpty)
        #expect(m.passphrase.value.isEmpty)
        #expect(m.submittedPassphrase.value.isEmpty)
        #expect(m.sheet == .importKey)
    }

    @Test func importKeepsPassphraseFromConfirm() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-keys-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let pipe = directory.appendingPathComponent("id_pipe")
        #expect(mkfifo(pipe.path, 0o600) == 0)
        let content = "mock key \(UUID().uuidString)\n"

        let m = await s.entered()
        m.open(.importKey)
        s.picker.answer = pipe.path
        await m.chooseFile()
        m.name = "2"
        m.passphrase.value = "3"
        let confirming = Task { await m.confirm() }
        try await s.fixture.waitUntil { m.pending == .importKey }
        #expect(m.submittedPassphrase.value == "3")
        m.passphrase.value = "4"
        try await Task.detached {
            let writer = try FileHandle(forWritingTo: pipe)
            try writer.write(contentsOf: Data(content.utf8))
            try writer.close()
        }.value
        await confirming.value
        #expect(s.recording.imports == [RecordingKeys.Imported(name: "2", text: content, passphrase: "3")])
        #expect(m.submittedPassphrase.value.isEmpty)
    }

    @Test func cancelDuringReadImportsNothing() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-keys-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let pipe = directory.appendingPathComponent("id_pipe")
        #expect(mkfifo(pipe.path, 0o600) == 0)

        let m = await s.entered()
        for dismiss in [m.cancel, m.discard] {
            m.open(.importKey)
            s.picker.answer = pipe.path
            await m.chooseFile()
            m.name = "2"
            m.passphrase.value = "3"
            let confirming = Task { await m.confirm() }
            try await s.fixture.waitUntil { m.pending == .importKey }
            dismiss()
            try await Task.detached {
                let writer = try FileHandle(forWritingTo: pipe)
                try writer.write(contentsOf: Data("mock key\n".utf8))
                try writer.close()
            }.value
            await confirming.value
            #expect(s.recording.imports.isEmpty)
            #expect(m.keyText.value.isEmpty)
            #expect(m.submittedPassphrase.value.isEmpty)
        }
    }

    @Test func readEndingAfterReopenLeavesNewSheet() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-keys-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        let pipe = directory.appendingPathComponent("id_pipe")
        #expect(mkfifo(pipe.path, 0o600) == 0)

        let m = await s.entered()
        m.open(.importKey)
        s.picker.answer = pipe.path
        await m.chooseFile()
        m.name = "2"
        m.passphrase.value = "3"
        let confirming = Task { await m.confirm() }
        try await s.fixture.waitUntil { m.pending == .importKey }
        m.discard()
        m.open(.importKey)
        await m.chooseFile()
        m.name = "5"
        m.passphrase.value = "6"
        try await Task.detached {
            let writer = try FileHandle(forWritingTo: pipe)
            try writer.write(contentsOf: Data("mock key\n".utf8))
            try writer.close()
        }.value
        await confirming.value
        #expect(s.recording.imports.isEmpty)
        #expect(m.sheet == .importKey)
        #expect(m.name == "5")
        #expect(m.passphrase.value == "6")
        #expect(m.file == pipe.path)
        #expect(m.pending == nil)
        #expect(m.failure == nil)
    }

    @Test func deploymentRows() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(deployKey)
        let rows = try #require(s.store.snapshot.selected?.deployments)
        #expect(rows.map(\.status.outcome) == [.warning, .warning, .failed, .pending])
        #expect(rows[0].status.action == .resume)
        #expect(rows[2].status.detail?.isEmpty == false)
        #expect(rows[2].status.action == nil)
        #expect(rows.map(KeysModel.identifier) == rows.map { "key-deployment-\($0.id)" })
        let action = try #require(rows[0].status.action)
        await m.deploymentAction(rows[0], action)
        #expect(s.recording.actions == [.init(deployment: rows[0].id, action: .resume)])
    }

    @Test func deleteInUse() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(deployKey)
        s.confirmer.answer = false
        await m.delete()
        #expect(s.store.snapshot.keys.count == 2)
        #expect(m.failure == nil)
        s.confirmer.answer = true
        await m.delete()
        #expect(s.confirmer.asked.map(\.title) == [L("ui-key-delete-confirm"), L("ui-key-delete-confirm")])
        #expect(s.confirmer.asked.last?.identifier == "key-delete")
        #expect(s.store.snapshot.keys.contains { $0.id == deployKey })
        let failure = try #require(m.failure)
        #expect(failure.action == .delete)
        #expect(!failure.message.isEmpty)
        #expect(m.error(.delete) == failure.message)

        m.select(spareKey)
        await m.delete()
        #expect(!s.store.snapshot.keys.contains { $0.id == spareKey })
        #expect(m.failure == nil)
    }

    private func deploySpare(_ s: Scene, _ m: KeysModel) async throws -> DeploymentView {
        let host = Fixture.Showcase.hosts[4]
        m.select(spareKey)
        let target = try #require(s.store.snapshot.targets.first { $0.connection == host })
        m.pickTarget(KeysModel.value(target))
        await m.deploy()
        return try #require(s.store.snapshot.selected?.deployments.first { $0.connection == host })
    }

    private func passwordOnly(_ s: Scene, _ host: String) async throws {
        try await s.stores.editor.open(id: host, group: nil).get()
        s.stores.editor.setAuth(auth: [.password])
        _ = try await s.stores.editor.save().get()
    }

    private func spareRow(_ s: Scene, _ id: String) throws -> DeploymentView {
        try #require(s.store.snapshot.selected?.deployments.first { $0.id == id })
    }

    @Test func revokeAsksThenRevokes() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let row = try await deploySpare(s, m)
        #expect(row.status.revokeAction == .revoke)
        #expect(row.status.revoke == nil)
        #expect(s.store.snapshot.keys.first { $0.id == spareKey }?.deployed == 1)
        #expect(EditorModel.revokeLabel(.revoke) == "ui-deploy-revoke")
        #expect(EditorModel.revokeLabel(.resume) == "ui-deploy-revoke-resume")
        s.confirmer.answer = false
        await m.revoke(row)
        #expect(m.failure == nil)
        s.confirmer.answer = true
        await m.revoke(row)
        let asked = try #require(s.confirmer.asked.last)
        #expect(s.confirmer.asked.count == 2)
        #expect(asked.identifier == "deployment-revoke")
        #expect(asked.title == L("ui-deploy-revoke-confirm"))
        #expect(asked.action == L("ui-deploy-revoke"))
        #expect(asked.message == "\(row.name) · \(row.target)")
        #expect(m.failure == nil)
        let revoked = try spareRow(s, row.id)
        #expect(revoked.status.revoke?.isEmpty == false)
        #expect(revoked.status.revokeAction == nil)
        #expect(s.store.snapshot.keys.first { $0.id == spareKey }?.deployed == 0)
    }

    @Test func revokeOnManualConfirmation() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let row = try await deploySpare(s, m)
        s.fixture.app.mockAlternative(alternative: .confirm)
        s.confirmer.answers = [.action, .cancel]
        await m.revoke(row)
        #expect(s.confirmer.asked.map(\.identifier) == ["deployment-revoke", "deployment-revoke-manual"])
        let manual = s.confirmer.asked[1]
        #expect(manual.title == L("ui-deploy-revoke-manual"))
        #expect(manual.action == L("ui-deploy-revoke"))
        #expect(!manual.message.isEmpty)
        #expect(m.failure == nil)
        #expect(try spareRow(s, row.id).status.revokeAction == .revoke)

        await m.revoke(row)
        #expect(m.failure == nil)
        #expect(try spareRow(s, row.id).status.revokeAction == nil)
    }

    @Test(arguments: [RokanKit.Answer.cancel, .other, .action])
    func deleteAsksToRevokeFirst(_ answer: RokanKit.Answer) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let row = try await deploySpare(s, m)
        try await passwordOnly(s, Fixture.Showcase.hosts[4])
        s.confirmer.answers = [.action, answer]
        await m.delete()
        #expect(s.confirmer.asked.map(\.identifier) == ["key-delete", "delete-revoke"])
        let question = try #require(s.confirmer.asked.last)
        #expect(question.title == L("ui-delete-revoke-title"))
        #expect(question.action == L("ui-delete-revoke-then-delete"))
        #expect(question.other == L("ui-delete-revoke-local-only"))
        let lines = question.message.components(separatedBy: "\n")
        #expect(lines.count == 3)
        #expect(lines[1].hasPrefix("\(row.name) · spare · "))
        #expect(lines[2] == L("ui-delete-revoke-keeps"))
        #expect(m.failure == nil)
        #expect(s.store.snapshot.keys.contains { $0.id == spareKey } == (answer == .cancel))
    }

    @Test func changedTargetOnlyOffersLocalDeletion() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        let row = try await deploySpare(s, m)
        try await passwordOnly(s, row.connection)
        s.fixture.app.mockRevokeUnanswered(on: true)
        await m.revoke(row)
        #expect(try spareRow(s, row.id).status.revokeAction == .resume)
        let editor = s.stores.editor
        try await editor.open(id: row.connection, group: nil).get()
        editor.setText(field: .user, value: "changed")
        _ = try await editor.save().get()
        s.confirmer.answers = [.action, .action]
        await m.delete()
        let question = try #require(s.confirmer.asked.last)
        #expect(question.identifier == "delete-revoke")
        #expect(question.action == L("ui-delete-revoke-local-only"))
        #expect(question.other == nil)
        #expect(question.message.contains("Target changed"))
    }

    @Test func aLockEndsRevokeAndTheQuestion() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = s.fixture.model
        let m = await s.entered()
        let row = try await deploySpare(s, m)
        try await passwordOnly(s, Fixture.Showcase.hosts[4])
        try await s.fixture.app.setPassword(current: nil, newPassword: "test-password")
        let flow = RevokeFlow(keys: s.store, app: model, confirmer: s.confirmer)
        let runs: [@MainActor () async -> Void] = [
            { await m.revoke(row) },
            { _ = await flow.delete(.key(id: spareKey)) },
        ]
        for run in runs {
            s.confirmer.hold()
            let asked = s.confirmer.asked.count
            let running = Task { await run() }
            try await s.fixture.waitUntil { s.confirmer.asked.count == asked + 1 }
            await model.lockApp()
            try await s.fixture.waitUntil { model.lock.locked }
            s.confirmer.release()
            await running.value
            await model.unlock(password: "test-password")
            try await s.fixture.waitUntil { !model.lock.locked }
        }
        #expect(s.confirmer.asked.map(\.identifier) == ["deployment-revoke", "delete-revoke"])
        #expect(m.failure == nil)
    }

    @Test func rename() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.entered()
        m.select(spareKey)
        m.open(.rename)
        #expect(m.name == "spare")
        m.name = "2"
        await m.confirm()
        #expect(s.store.snapshot.keys.first { $0.id == spareKey }?.name == "2")
        #expect(s.store.snapshot.selected?.name == "2")
        #expect(m.sheet == nil)
    }

    private func keysWindow(_ s: Scene, tab: KeysTab) -> (NSView, NSWindow) {
        let state = WindowState()
        state.keysTab = tab
        let hosting = NSHostingView(rootView: KeysSection().environment(state)
            .environment(s.fixture.model).environment(s.fixture.model.settings).environment(s.store)
            .environment(\.filePicker, s.picker).environment(\.pasteboard, s.pasteboard).environment(\.confirmer, s.confirmer))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1216, height: 832), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        return (hosting, window)
    }

    @Test func keysPageHasNoHostSpecificGroup() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        AX.enable(true)
        defer { AX.enable(false) }
        let (hosting, window) = keysWindow(s, tab: .keys)
        defer { window.contentView = nil; window.close() }
        try await s.fixture.waitUntil(laying: hosting) { AX.find("key-generate", in: window) != nil }
        #expect(AX.find("key-import", in: window) != nil)
        #expect(AX.find("keys-change-root", in: window) != nil)
        #expect(AX.find("key-generate-derived", in: window) == nil)
        #expect(AX.find("keys-group-derived", in: window) == nil)
        #expect(AX.find("keys-rotate-all", in: window) == nil)
    }
}
