// Tests the connection editor with a recording mock wrapper. Use fake credentials because CountingEditor
// retains password arguments. Repeat address parsing across commit paths because dictionary order can vary.
import AppKit
import SwiftUI
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

final class CountingEditor: EditorProtocol, @unchecked Sendable {
    private let real: any EditorProtocol
    private let lock = NSLock()
    private var recorded: [String?] = []
    private var recordedProxy: [String?] = []
    private var gates: [String: AsyncStream<Void>] = [:]
    private var releases: [String: AsyncStream<Void>.Continuation] = [:]
    private var entered: [String] = []
    private var failing: Set<String> = []

    struct Failed: Error {}

    init(_ real: any EditorProtocol) {
        self.real = real
    }

    var passwords: [String?] { lock.withLock { recorded } }
    var proxyPasswords: [String?] { lock.withLock { recordedProxy } }
    var calls: [String] { lock.withLock { entered } }

    func hold(_ call: String) {
        let (gate, release) = AsyncStream<Void>.makeStream()
        lock.withLock { (gates[call], releases[call]) = (gate, release) }
    }

    func fail(_ call: String) { lock.withLock { _ = failing.insert(call) } }
    func pass(_ call: String) { lock.withLock { releases.removeValue(forKey: call) }?.yield() }

    private func enter(_ call: String) async throws {
        let (gate, fail) = lock.withLock {
            entered.append(call)
            return (gates.removeValue(forKey: call), failing.contains(call))
        }
        if let gate { for await _ in gate { break } }
        if fail { throw Failed() }
    }

    func close() { real.close() }
    func deploymentAction(deployment: String, action: DeploymentAction) async throws {
        try await enter("deploy")
        try await real.deploymentAction(deployment: deployment, action: action)
    }
    func duplicate(id: String) async throws { try await real.duplicate(id: id) }
    func open(id: String?, group: String?) async throws {
        try await enter("open")
        try await real.open(id: id, group: group)
    }
    func removeHostKey(fingerprint: String) async throws {
        try await enter("removeHostKey")
        try await real.removeHostKey(fingerprint: fingerprint)
    }
    func save(approval: MoveApproval?) async throws -> String {
        try await enter("save")
        return try await real.save(approval: approval)
    }
    func setAuth(auth: [AuthChoice]) { real.setAuth(auth: auth) }
    func setJump(jump: [String]) { real.setJump(jump: jump) }
    func setProxy(proxy: ProxyInput?) { real.setProxy(proxy: proxy) }
    func setTags(tags: [String]) { real.setTags(tags: tags) }
    func setText(field: EditorField, value: String) { real.setText(field: field, value: value) }
    func setKeepalive(choice: String) { real.setKeepalive(choice: choice) }
    func setEncoding(choice: String) { real.setEncoding(choice: choice) }
    func setForwardAgent(on: Bool) { real.setForwardAgent(on: on) }
    func setShellIntegration(on: Bool) { real.setShellIntegration(on: on) }
    func setKeep(on: Bool) { real.setKeep(on: on) }
    func test() -> [EditorField] { real.test() }
    func cancelTest() { real.cancelTest() }
    func state() -> EditorSnapshot { real.state() }

    func setPassword(password: String?) {
        lock.withLock { recorded.append(password) }
        real.setPassword(password: password)
    }

    func setProxyPassword(password: String?) {
        lock.withLock { recordedProxy.append(password) }
        real.setProxyPassword(password: password)
    }
}

@MainActor struct EditorTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let editor: EditorStore
        let counting: CountingEditor
        let window: WindowState
        let confirmer: AnsweringConfirmer

        func open(_ id: String?) async throws -> EditorModel {
            try await editor.open(id: id, group: nil).get()
            window.sheet = .editor
            return EditorModel(
                editor: editor, hosts: stores.hosts, keys: stores.keys, window: window, app: fixture.model, confirmer: confirmer
            )
        }
    }

    private let hosts = Fixture.Showcase.hosts

    private func scene(_ scenario: MockScenario = Fixture.showcase) async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(scenario)
        if scenario == .locked {
            await fixture.model.unlock(password: "test-password")
            try await fixture.waitUntil { stores.hosts.snapshot.total == 3 }
        } else {
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        }
        let counting = CountingEditor(fixture.app.editor())
        return Scene(
            fixture: fixture, stores: stores, editor: EditorStore(editor: counting, bridge: fixture.bridge), counting: counting,
            window: WindowState(), confirmer: AnsweringConfirmer(true)
        )
    }

    private func add(_ identifier: String, _ m: EditorModel) throws {
        let choice = try #require(m.authChoices.first { $0.identifier == identifier })
        m.addAuth(choice.value)
    }

    private func type(_ m: EditorModel, _ field: EditorModel.Field, _ value: String) {
        m.edit(field, value)
        m.commit(field)
    }

    @Test(arguments: [false, true]) func newSaveCreatesHost(connect: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        type(m, .text(.host), "10.9.9.9")
        type(m, .text(.user), "root")
        try add("editor-auth-add-agent", m)
        if connect {
            let result = try #require(await m.saveAndConnect())
            guard case .connected(let tab) = result else {
                Issue.record("expected connected, got \(result)")
                return
            }
            #expect(s.stores.sessions.activeTab?.id == tab)
            #expect(s.fixture.model.page == .terminal)
        } else {
            #expect(await m.save())
        }
        try await s.fixture.waitUntil { s.stores.hosts.snapshot.total == Fixture.Showcase.total + 1 }
        #expect(s.window.sheet == nil)
        #expect(!s.editor.snapshot.open)
    }

    @Test(arguments: [
        (EditorField.host, "10.8.8.8", true), (.startup, "htop", true),
        (.host, "", false), (.startup, String(repeating: "a", count: 1025), false),
    ])
    func savingDraftsValidatesAndFlushesFields(field: EditorField, value: String, valid: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        m.edit(.text(field), value)
        if valid {
            #expect(await m.save())
            let reopened = try await s.open(hosts[9])
            #expect(reopened.text(.text(field)) == value)
            return
        }
        #expect(!(await m.save()))
        let message = try #require(s.editor.snapshot.errors.first { $0.field == field }?.message)
        #expect(!message.isEmpty && m.fieldError(field) == message)
        #expect(m.formError == nil)
        #expect(s.window.sheet == .editor)
    }

    @Test func revisionConflictKeepsEdits() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        type(m, .text(.notes), "kept")
        try await s.stores.hosts.setTags(id: hosts[9], tags: ["x"]).get()
        #expect(!(await m.save()))
        #expect(m.formError != nil)
        #expect(m.text(.text(.notes)) == "kept")
        #expect(s.window.sheet == .editor)
        #expect(await m.save())
        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.notes == "kept")
        #expect(s.editor.snapshot.tags == ["x"])
    }

    @Test func passwordSemantics() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let untouched = try await s.open(hosts[4])
        #expect(s.editor.snapshot.hasPassword)
        #expect(await untouched.save())
        #expect(s.counting.passwords.isEmpty)

        let m = try await s.open(hosts[4])
        m.clearPassword()
        #expect(s.counting.passwords == [""])
        #expect(!s.editor.snapshot.hasPassword)
        m.typePassword("1")
        #expect(await m.save())
        #expect(s.counting.passwords == ["", "1"])
        _ = try await s.open(hosts[4])
        #expect(s.editor.snapshot.hasPassword)
    }

    @Test func aChangeFromElsewhereSurvivesTheSaveAfterAConflict() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[4])
        m.clearPassword()
        type(m, .text(.name), "renamed")
        #expect(s.fixture.app.mockMoveHost(id: hosts[4], host: "moved.example"))
        #expect(!(await m.save()))
        #expect(await m.save())
        _ = try await s.open(hosts[4])
        let saved = s.editor.snapshot
        #expect((saved.host, saved.name, saved.hasPassword) == ("moved.example", "renamed", true))
    }

    @Test func secretsClearedOnEveryExit() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let exits: [(EditorModel) async -> Void] = [
            { _ = await $0.save() },
            { await $0.cancel() },
            { $0.dismissed() },
            { m in
                m.edit(.text(.host), "")
                #expect(!(await m.save()))
            },
        ]
        for exit in exits {
            let m = try await s.open(hosts[4])
            m.typePassword("1")
            m.typeProxyPassword("2")
            await exit(m)
            #expect(m.password.value.isEmpty)
            #expect(m.proxyPassword.value.isEmpty)
        }
        #expect(s.confirmer.asked.count == 1)
    }

    private func setProxy(_ m: EditorModel) {
        m.setProxyKind(.socks5)
        type(m, .proxyHost, "127.0.0.1")
        type(m, .proxyPort, "1080")
    }

    @Test func clearedWarnings() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[4])
        #expect(!s.editor.snapshot.passwordClearedOnSave)
        type(m, .text(.host), "10.1.1.1")
        #expect(s.editor.snapshot.passwordClearedOnSave)
        m.typePassword("2")
        m.commitPassword()
        #expect(m.password.value.isEmpty)
        #expect(s.counting.passwords == ["2"])
        #expect(!s.editor.snapshot.passwordClearedOnSave)
        await m.cancel()

        let proxied = try await s.open(hosts[9])
        setProxy(proxied)
        proxied.typeProxyPassword("p")
        #expect(await proxied.save())
        #expect(s.counting.proxyPasswords == ["p"])
        #expect(s.counting.passwords == ["2"])

        let reopened = try await s.open(hosts[9])
        #expect(s.editor.snapshot.hasProxyPassword)
        #expect(!s.editor.snapshot.proxyPasswordClearedOnSave)
        type(reopened, .proxyHost, "127.0.0.2")
        #expect(s.editor.snapshot.proxyPasswordClearedOnSave)
    }

    @Test func multipleAuthMethodsShowASummaryAndCanBeReordered() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        #expect(m.authSummary == nil)
        try add("editor-auth-add-password", m)
        #expect(m.authSummary == nil)
        try add("editor-auth-add-agent", m)
        #expect(m.authSummary == "\(L("ui-auth-password")) · \(L("ui-auth-agent"))")
        #expect(m.authKind == nil)
        m.openAdvanced(.auth)
        #expect(m.advanced && m.section == .auth)
        #expect(!s.fixture.model.settings.snapshot.editorAdvanced)
        #expect(s.editor.snapshot.auth == [.password, .agent])
        #expect(m.authChoices.first { $0.identifier == "editor-auth-add-password" }?.enabled == false)
        m.moveAuth(1, up: true)
        #expect(s.editor.snapshot.auth == [.agent, .password])
        m.typePassword("1")
        m.removeAuth(1)
        #expect(s.editor.snapshot.auth == [.agent])
        #expect(m.password.value.isEmpty)
    }

    @Test func agentPath() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        try add("editor-auth-add-agent-path", m)
        type(m, .agentPath(0), "/tmp/1")
        #expect(s.editor.snapshot.auth.contains(.agentPath(path: "/tmp/1")))
        #expect(m.authTitle(.agentPath(path: "/tmp/1")) == L("ui-auth-agent-path"))
    }

    @Test func jumpAndProxy() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        let jump = try #require(m.jumpChoices.first { $0.identifier == "editor-jump-add-\(hosts[0])" })
        m.addJump(jump.value)
        #expect(m.jumpChoices.first { $0.value == hosts[0] }?.enabled == false)
        m.setProxyKind(.socks5)
        type(m, .proxyHost, "127.0.0.1")
        m.edit(.proxyPort, "1080")
        #expect(await m.save())

        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.jump == [hosts[0]])
        #expect(s.editor.snapshot.proxy == ProxyInput(kind: .socks5, host: "127.0.0.1", port: "1080", user: ""))
    }

    @Test func tagFocusLossCommitsOnlyNonblankDrafts() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        let chips = ChipsField(tags: [], text: "", change: m.typeTag, submit: { m.submitTag() },
                               deleteBackward: m.deleteTagBackward, remove: m.removeTag)
        let view = NSHostingView(rootView: chips.environment(s.fixture.model.settings))
        view.frame = NSRect(x: 0, y: 0, width: 320, height: 80)
        view.layoutSubtreeIfNeeded()
        var stack: [NSView] = [view]
        while let child = stack.popLast() {
            guard let field = child as? FocusingField else {
                stack += child.subviews
                continue
            }
            for draft in ["  alpha  ", "   "] {
                m.typeTag(draft)
                field.editing?(false)
                #expect(m.tagText.isEmpty)
                #expect(s.editor.snapshot.tags == ["alpha"])
            }
            return
        }
        Issue.record("Tag field missing")
    }

    @Test func tagsChips() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        m.typeTag("1")
        #expect(m.submitTag())
        m.typeTag("2,")
        #expect(s.editor.snapshot.tags == ["1", "2"])
        #expect(m.tagText.isEmpty)
        #expect(m.deleteTagBackward())
        #expect(s.editor.snapshot.tags == ["1"])
        m.typeTag("3")
        #expect(!m.deleteTagBackward())
        #expect(s.editor.snapshot.tags == ["1"])
    }

    @Test func unsupportedProxyMustBeReplacedBeforeSaving() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[2])
        type(m, .text(.user), "admin")
        try add("editor-auth-add-keyboard", m)
        #expect(await !m.save())
        #expect(m.fieldError(.proxy)?.contains("ProxyCommand") == true)
        #expect(s.stores.hosts.hosts.requiresEdit(id: hosts[2]))
        m.setProxyKind(.socks5)
        type(m, .proxyHost, "127.0.0.1")
        m.edit(.proxyPort, "1080")
        #expect(await m.save())
        #expect(!s.stores.hosts.hosts.requiresEdit(id: hosts[2]))
    }

    @Test func newConnectionConfirmsBeforeReplacingUnsavedDrafts() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = try await s.open(hosts[9])
        s.window.activeEditor = model
        model.edit(.text(.notes), "unsaved")
        s.confirmer.answer = false
        await s.window.newConnection(app: s.fixture.model, editor: s.editor)
        #expect(s.editor.snapshot.id == hosts[9] && model.dirty)
        s.confirmer.answer = true
        await s.window.newConnection(app: s.fixture.model, editor: s.editor)
        #expect(s.confirmer.asked.count == 2)
        #expect(s.editor.snapshot.open && s.editor.snapshot.id == nil && s.window.sheet == .editor)
        model.dismissed()
        #expect(s.editor.snapshot.open)
    }

    @Test(arguments: [false, true]) func dirtyCancelConfirms(committed: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let clean = try await s.open(hosts[9])
        await clean.cancel()
        #expect(s.confirmer.asked.isEmpty)
        #expect(s.window.sheet == nil && !s.editor.snapshot.open)

        let typed = try await s.open(hosts[9])
        typed.edit(.text(.notes), "n")
        if committed { typed.commit(.text(.notes)) }
        #expect(s.editor.snapshot.dirty == committed)
        s.confirmer.answer = false
        await typed.cancel()
        #expect(s.confirmer.asked.map(\.title) == [L("ui-discard-confirm")])
        #expect(s.confirmer.asked.first?.action == L("ui-discard"))
        #expect(s.confirmer.asked.first?.cancel == L("ui-keep-editing"))
        #expect(s.window.sheet == .editor && s.editor.snapshot.open)
        s.confirmer.answer = true
        await typed.cancel()
        #expect(s.window.sheet == nil && !s.editor.snapshot.open)
    }

    @Test func hostKeyRemove() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[7])
        #expect(s.editor.snapshot.hostKeys.count == 2)
        let first = s.editor.snapshot.hostKeys[0]
        s.confirmer.answer = false
        await m.removeHostKey(first, from: m.saves)
        #expect(s.editor.snapshot.hostKeys.count == 2)
        s.confirmer.answer = true
        await m.removeHostKey(first, from: m.saves)
        #expect(s.confirmer.asked.map(\.title) == [L("ui-hostkey-remove-confirm"), L("ui-hostkey-remove-confirm")])
        #expect(s.editor.snapshot.hostKeys.count == 1)
        #expect(!s.editor.snapshot.hostKeys.contains(first))
        #expect(m.formError == nil)
    }

    @Test func deploymentRowsOfferResumeAndKeepFailuresWithTheAction() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        _ = try await s.open(hosts[8])
        let failed = try #require(s.editor.snapshot.deployments.first)
        #expect(failed.status.outcome == .failed)
        #expect(failed.status.action == nil)
        let m = try await s.open(hosts[6])
        let interrupted = try #require(s.editor.snapshot.deployments.first)
        #expect(interrupted.status.outcome == .warning)
        #expect(interrupted.status.action == .resume)
        #expect(EditorModel.actionLabel(.resume) == "ui-deploy-resume")
        await m.deploy(interrupted, .verify)
        let message = try #require(m.error(.deployment(interrupted.id)))
        #expect(!message.isEmpty)
        #expect(m.formError == nil)
        await m.deploy(interrupted, .resume)
        #expect(m.error(.deployment(interrupted.id)) == nil)
    }

    @Test func revokeFromADeploymentRow() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let keys = s.stores.keys
        keys.select(id: Fixture.Showcase.spareKey)
        let target = try #require(keys.snapshot.targets.first { $0.connection == hosts[4] })
        try await keys.deploy(key: Fixture.Showcase.spareKey, connection: hosts[4], target: target.target).get()
        let m = try await s.open(hosts[4])
        let row = try #require(s.editor.snapshot.deployments.first)
        #expect(row.status.revokeAction == .revoke)
        await m.revoke(row)
        #expect(s.confirmer.asked.map(\.identifier) == ["deployment-revoke"])
        #expect(s.fixture.app.mockCalls(call: MockCall.revoke) == 1)
        #expect(m.error(.deployment(row.id)) == nil)
        try await s.fixture.waitUntil { s.editor.snapshot.deployments.first?.status.revokeAction == nil }
        #expect(s.editor.snapshot.deployments.first?.status.revoke?.isEmpty == false)
    }

    @Test func removedMethodPersistsNoPassword() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        #expect(!s.editor.snapshot.hasPassword && !s.editor.snapshot.hasProxyPassword)
        try add("editor-auth-add-password", m)
        m.typePassword("1")
        m.commitPassword()
        #expect(s.counting.passwords == ["1"])
        m.removeAuth(try #require(s.editor.snapshot.auth.firstIndex(of: .password)))
        setProxy(m)
        m.typeProxyPassword("2")
        m.commitProxyPassword()
        m.setProxyKind(nil)
        #expect(await m.save())
        _ = try await s.open(hosts[9])
        #expect(!s.editor.snapshot.auth.contains(.password))
        #expect(!s.editor.snapshot.hasPassword)
        #expect(!s.editor.snapshot.hasProxyPassword)
    }

    @Test func proxyPasswordKeepClearSet() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        setProxy(m)
        m.typeProxyPassword("1")
        #expect(await m.save())
        #expect(try await s.open(hosts[9]).save())
        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.hasProxyPassword)

        let clear = try await s.open(hosts[9])
        clear.clearProxyPassword()
        #expect(await clear.save())
        _ = try await s.open(hosts[9])
        #expect(!s.editor.snapshot.hasProxyPassword)
        #expect(s.editor.snapshot.proxy != nil)

        let set = try await s.open(hosts[9])
        set.typeProxyPassword("2")
        set.commitProxyPassword()
        #expect(await set.save())
        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.hasProxyPassword)
        #expect(s.counting.proxyPasswords == ["1", "", "2"])
    }

    @Test(arguments: [false, true]) func saveLocksForm(connect: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        let notes = s.editor.snapshot.notes
        let auth = s.editor.snapshot.auth
        s.counting.hold("save")
        if connect { s.counting.fail("save") }
        let saving = Task { connect ? await m.saveAndConnect() != nil : await m.save() }
        try await s.fixture.waitUntil { s.counting.calls.contains("save") }
        #expect(m.busy && m.pending == (connect ? .connect : .save))
        type(m, .text(.notes), "late")
        try add("editor-auth-add-keyboard", m)
        m.setProxyKind(.http)
        #expect(m.text(.text(.notes)) == notes)
        #expect(s.editor.snapshot.auth == auth)
        #expect(s.editor.snapshot.proxy == nil)
        s.counting.pass("save")
        #expect(await saving.value == !connect)
        if connect {
            #expect(m.pending == nil)
            #expect(s.window.sheet == .editor)
            let error = try #require(m.formError)
            m.edit(.text(.notes), m.text(.text(.notes)))
            m.setForwardAgent(s.editor.snapshot.forwardAgent)
            #expect(m.formError == error)
            m.edit(.text(.notes), "corrected")
            #expect(m.formError == nil)
            #expect(!(await m.save()))
            m.test()
            #expect(m.formError != nil)
            m.setForwardAgent(!s.editor.snapshot.forwardAgent)
            #expect(m.formError == nil)
        } else {
            _ = try await s.open(hosts[9])
            #expect(s.editor.snapshot.notes == notes)
        }
    }

    @Test func overlappingActionFailuresKeepEachOther() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[7])
        let key = try #require(s.editor.snapshot.hostKeys.first)
        let row = try #require(s.editor.snapshot.deployments.first)
        s.counting.fail("removeHostKey")
        s.counting.fail("deploy")
        for first in ["removeHostKey", "deploy"] {
            s.counting.hold("removeHostKey")
            s.counting.hold("deploy")
            let entered = s.counting.calls.count
            let removing = Task { [saves = m.saves] in await m.removeHostKey(key, from: saves) }
            let deploying = Task { await m.deploy(row, .verify) }
            try await s.fixture.waitUntil { s.counting.calls.count == entered + 2 }
            if first == "deploy" {
                #expect(m.error(.hostKey(key.fingerprint)) == nil)
                #expect(m.error(.deployment(row.id)) == nil)
            }
            s.counting.pass(first)
            await (first == "deploy" ? deploying : removing).value
            s.counting.pass(first == "deploy" ? "removeHostKey" : "deploy")
            await removing.value
            await deploying.value
            #expect(m.error(.hostKey(key.fingerprint)) != nil, "\(first) first")
            #expect(m.error(.deployment(row.id)) != nil, "\(first) first")
        }
    }

    @Test func hostKeyRemovalAndSaveExclude() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[7])
        let key = try #require(s.editor.snapshot.hostKeys.first)
        s.confirmer.hold()
        let removing = Task { [saves = m.saves] in await m.removeHostKey(key, from: saves) }
        try await s.fixture.waitUntil { !s.confirmer.asked.isEmpty }
        s.counting.hold("save")
        let saving = Task { await m.save() }
        try await s.fixture.waitUntil { s.counting.calls.contains("save") }
        s.confirmer.release()
        await removing.value
        #expect(!s.counting.calls.contains("removeHostKey"))
        s.counting.pass("save")
        #expect(await saving.value)

        let m4 = try await s.open(hosts[7])
        let clicked = m4.saves
        #expect(await m4.save())
        await m4.removeHostKey(key, from: clicked)
        #expect(s.confirmer.asked.count == 1)
        #expect(!s.counting.calls.contains("removeHostKey"))

        let m3 = try await s.open(hosts[7])
        s.confirmer.hold()
        let late = Task { [saves = m3.saves] in await m3.removeHostKey(key, from: saves) }
        try await s.fixture.waitUntil { s.confirmer.asked.count == 2 }
        #expect(await m3.save())
        s.confirmer.release()
        await late.value
        #expect(!s.counting.calls.contains("removeHostKey"))

        let m2 = try await s.open(hosts[7])
        #expect(s.editor.snapshot.hostKeys.contains(key))
        s.counting.hold("removeHostKey")
        let removing2 = Task { [saves = m2.saves] in await m2.removeHostKey(key, from: saves) }
        try await s.fixture.waitUntil { s.counting.calls.contains("removeHostKey") }
        #expect(m2.removing == key.fingerprint)
        #expect(!(await m2.save()))
        #expect(await m2.saveAndConnect() == nil)
        #expect(s.counting.calls.filter { $0 == "save" }.count == 3)
        s.counting.pass("removeHostKey")
        await removing2.value
        #expect(m2.removing == nil)
        #expect(!s.editor.snapshot.hostKeys.contains(key))
    }

    @Test(arguments: [false, true]) func editorModePersistence(fail: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let settings = s.fixture.model.settings
        #expect(!settings.snapshot.editorAdvanced)
        let fresh = try await s.open(nil)
        #expect(!fresh.advanced)
        if fail { s.fixture.app.mockFailNext(call: MockCall.saveSettings) }
        await fresh.setAdvanced(true).value
        #expect(fresh.advanced)
        if fail {
            #expect(fresh.modeStatus.error?.isEmpty == false)
            await fresh.setAdvanced(false).value
            #expect(fresh.modeStatus.error == nil && !settings.snapshot.editorAdvanced)
            return
        }
        #expect(fresh.advanced && settings.snapshot.editorAdvanced)
        #expect(try await s.open(nil).advanced)
        await fresh.setAdvanced(false).value
        #expect(!settings.snapshot.editorAdvanced)

        let proxied = try await s.open(hosts[3])
        #expect(proxied.advanced)
        #expect(!settings.snapshot.editorAdvanced)
        try await s.stores.hosts.setTags(id: hosts[4], tags: []).get()
        #expect(!(try await s.open(hosts[4]).advanced))
    }

    @Test func theAuthSegmentMapsToOneMethod() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        #expect(m.authKindChoices.map(\.value) == [.password, .key, .agent])
        let plain = try #require(s.editor.snapshot.options.keys.first).id
        #expect(m.authKind == nil)
        m.pickAuth(.password)
        #expect(s.editor.snapshot.auth == [.password] && m.authKind == .password)
        m.typePassword("1")
        m.pickAuth(.key)
        #expect(m.password.value.isEmpty && s.counting.passwords.isEmpty)
        #expect(s.editor.snapshot.auth == [.key(id: plain)] && m.authKind == .key)
        let spare = try #require(m.keyChoices.last).value
        #expect(s.editor.snapshot.auth != [.key(id: spare)])
        m.setKey(spare)
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth == [.key(id: spare)])
        m.pickAuth(.agent)
        #expect(s.editor.snapshot.auth == [.agent] && m.authKind == .agent)
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth == [.key(id: spare)])
        m.pickAuth(.password)
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth == [.key(id: spare)])
    }

    @Test func theAuthSegmentFitsTheSimpleEditor() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await EditorTests().scene()
            defer { s.fixture.model.shutdown() }
            let theme = s.fixture.model.settings.theme
            let room = CGFloat(theme.metrics.editorSimpleWidth) - 2 * theme.spacing(4)
            for language in ["zh-Hans", "en", "ja", "ko", "ru"] {
                try await s.fixture.speaking(language) {
                    let m = try await s.open(nil)
                    let segment = SegControl(labelID: "ui-editor-section-auth", choices: m.authKindChoices, selected: m.authKind) { _ in }
                    let width = NSHostingView(rootView: segment.environment(s.fixture.model.settings)).fittingSize.width
                    #expect(width <= room, "\(language): \(width) of \(room)")
                }
            }
        }
    }

    @Test func aKindWithoutKeysKeepsTheMethods() async throws {
        let s = try await scene(.locked)
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth.isEmpty)
        #expect(m.authKind == .key)
        m.pickAuth(.agent)
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth == [.agent])
        #expect(m.authKind == .key)
        #expect(m.keyChoices.isEmpty)
        m.pickAuth(.password)
        m.typePassword("fake-typed-secret")
        m.pickAuth(.key)
        #expect(s.editor.snapshot.auth == [.password])
        #expect(m.password.value == "fake-typed-secret")
        m.pickAuth(.password)
        #expect(m.authKind == .password)
    }

    @Test(arguments: ["ssh://ops:fake-pass-1@10.0.0.9:22", "@10.0.0.9", "10.0.0.9:ssh", "[web.example]:22"])
    func refusedAddressesLeaveTheConnectionIntact(text: String) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        let before = s.editor.snapshot
        type(m, .text(.host), text)
        let after = s.editor.snapshot
        #expect((after.user, after.host, after.port) == (before.user, before.host, before.port))
        let error = try #require(m.fieldError(.host))
        guard text.contains("fake-pass-1") else {
            #expect(m.text(.text(.host)) == text)
            m.edit(.text(.host), "10.0.0.9")
            #expect(m.fieldError(.host) == nil)
            return
        }
        #expect(!error.contains("fake-pass-1") && !error.contains("ops"))
        #expect(!(await m.save()))
        #expect(m.revealed?.field == .host)
        #expect(s.window.sheet == .editor)
        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.user == before.user)
    }

    @Test(arguments: ["commit", "save", "test"]) func addressOverridesDrafts(path: String) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        for _ in 0..<4 {
            let m = try await s.open(hosts[9])
            m.edit(.text(.user), "root")
            m.edit(.text(.port), "2200")
            m.edit(.text(.host), "ops@10.0.0.7:2222")
            switch path {
            case "commit":
                m.commit(.text(.host))
                m.commit(.text(.user))
                m.commit(.text(.port))
            case "save":
                #expect(await m.save())
                _ = try await s.open(hosts[9])
            default: m.test()
            }
            let snapshot = s.editor.snapshot
            #expect((snapshot.user, snapshot.host, snapshot.port) == ("ops", "10.0.0.7", "2222"))
            s.editor.cancelTest()
        }
    }

    @Test func clearingStoredCredentialsAsksFirst() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[4])
        let before = s.editor.snapshot
        #expect(before.hasPassword)
        s.confirmer.answer = false
        m.edit(.text(.host), "10.1.1.1")
        #expect(!(await m.save()))
        #expect(s.confirmer.asked.map(\.identifier) == ["editor-clear-credentials"])
        #expect(s.confirmer.asked.last?.message == L("ui-editor-password-cleared"))
        #expect(s.window.sheet == .editor)
        #expect(s.editor.snapshot.passwordClearedOnSave)
        s.confirmer.answer = true
        #expect(await m.save())
        #expect(s.confirmer.asked.count == 2)
        _ = try await s.open(hosts[4])
        #expect(s.editor.snapshot.host == "10.1.1.1" && !s.editor.snapshot.hasPassword)

        let proxied = try await s.open(hosts[9])
        setProxy(proxied)
        proxied.typeProxyPassword("fake-proxy-secret")
        #expect(await proxied.save())
        #expect(s.confirmer.asked.count == 2)
        let moved = try await s.open(hosts[9])
        moved.edit(.proxyHost, "127.0.0.2")
        s.confirmer.answer = false
        #expect(await moved.saveAndConnect() == nil)
        #expect(s.confirmer.asked.last?.message == L("ui-editor-proxy-password-cleared"))
        _ = try await s.open(hosts[9])
        #expect(s.editor.snapshot.proxy?.host == "127.0.0.1" && s.editor.snapshot.hasProxyPassword)
    }

    @Test func aPastedAddressSplitsIntoUserHostAndPort() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        type(m, .text(.host), "deploy@203.0.113.26:2222")
        let snapshot = s.editor.snapshot
        #expect((snapshot.user, snapshot.host, snapshot.port) == ("deploy", "203.0.113.26", "2222"))
        m.edit(.text(.host), "ops@10.0.0.1")
        #expect(!(await m.save()))
        #expect(m.fieldError(.auth) != nil)
        #expect((s.editor.snapshot.user, s.editor.snapshot.host, s.editor.snapshot.port) == ("ops", "10.0.0.1", "2222"))

        let plain = try await s.open(hosts[9])
        plain.edit(.text(.user), "root")
        plain.edit(.text(.host), "10.0.0.8")
        #expect(await plain.save())
        _ = try await s.open(hosts[9])
        #expect((s.editor.snapshot.user, s.editor.snapshot.host) == ("root", "10.0.0.8"))
    }

    @Test func theSectionStaysWhenTheModeChanges() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[3])
        #expect(m.section == .basic && !m.navigated)
        m.select(.network)
        #expect(m.navigated)
        await m.setAdvanced(false).value
        await m.setAdvanced(true).value
        #expect(m.section == .network)
        #expect(s.editor.snapshot.jump == [hosts[0]])
        #expect(m.jumpTitle(hosts[0]) == "db-1")
        #expect(m.jumpAddress(hosts[0]) == "root@10.0.0.1")
        m.removeJump(0)
        #expect(s.editor.snapshot.jump.isEmpty)
    }

    @Test func aFailedSaveShowsTheSectionOfItsError() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(nil)
        #expect(!m.advanced)
        m.edit(.text(.host), "")
        m.test()
        let message = try #require(m.fieldError(.host))
        #expect(!message.isEmpty)
        #expect(!m.testing)
        #expect(m.testResult == nil)
        m.section = .notes
        #expect(!(await m.save()))
        #expect(m.fieldError(.host) != nil)
        #expect(!m.advanced && m.section == .basic)
        let first = try #require(m.revealed)
        #expect(first.field == .host)
        #expect(!(await m.save()))
        #expect(m.revealed?.field == .host && m.revealed != first)
        #expect(EditorModel.anchor(.host) == "editor-host-error")

        type(m, .text(.host), "10.9.9.9")
        type(m, .text(.user), "root")
        m.pickAuth(.agent)
        m.edit(.text(.startup), String(repeating: "a", count: 1025))
        #expect(!(await m.save()))
        #expect(m.fieldError(.startup) != nil)
        #expect(m.advanced && m.section == .session && m.revealed?.field == .startup)
        #expect(!s.fixture.model.settings.snapshot.editorAdvanced)

        m.section = .notes
        type(m, .text(.startup), "")
        type(m, .text(.port), "0")
        #expect(!(await m.save()))
        #expect(m.fieldError(.port) != nil)
        #expect(m.advanced && m.section == .basic)
    }

    @Test func dropdownsAndSwitchWriteThrough() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let existing = try await s.open(hosts[1])
        #expect(existing.text(.text(.startup)) == s.editor.snapshot.startup)
        let m = try await s.open(hosts[9])
        #expect(!s.editor.snapshot.dirty)
        #expect(s.editor.snapshot.keepalive != "60" && s.editor.snapshot.encoding != "gb18030" && !s.editor.snapshot.forwardAgent)
        try await passTest(s, m)
        m.setKeepalive(try #require(m.keepaliveChoices.first { $0.identifier == "editor-keepalive-60" }).value)
        #expect(m.testResult == nil)
        #expect(!m.testing)
        #expect(s.editor.snapshot.keepalive == "60")
        m.setEncoding(try #require(m.encodingChoices.first { $0.identifier == "editor-encoding-gb18030" }).value)
        #expect(s.editor.snapshot.encoding == "gb18030")
        m.setForwardAgent(true)
        #expect(s.editor.snapshot.forwardAgent)
        #expect(s.editor.snapshot.dirty)
    }

    @Test(arguments: [false, true]) func shellIntegrationAndKeepToggleAndSave(keep: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        let on = { keep ? s.editor.snapshot.keep : s.editor.snapshot.shellIntegration }
        #expect(!on())
        if keep { m.setKeep(true) } else { m.setShellIntegration(true) }
        #expect(on())
        #expect(s.editor.snapshot.dirty)
        #expect(await m.save())
        _ = try await s.open(hosts[9])
        #expect(on())
    }

    private func parkTest(_ s: Scene, _ m: EditorModel) async throws {
        s.fixture.app.mockPromptNext(prompt: .password)
        m.test()
        try await s.fixture.waitUntil { m.testing && !s.stores.prompts.snapshot.pending.isEmpty }
    }

    private func passTest(_ s: Scene, _ m: EditorModel) async throws {
        m.test()
        try await s.fixture.waitUntil { m.testResult?.passed == true }
    }

    @Test func connectionTestFlushesDraftsAndReportsSuccessiveResults() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        m.edit(.text(.host), "10.7.7.7")
        try await parkTest(s, m)
        #expect(s.editor.snapshot.host == "10.7.7.7")
        #expect(m.testing && m.testResult == nil)
        m.edit(.text(.host), m.text(.text(.host)))
        m.typePassword("")
        m.typeProxyPassword("")
        m.typeTag("")
        #expect(m.testing)
        let prompts = s.stores.prompts
        prompts.answerPassword(id: try #require(prompts.snapshot.pending.first).id, password: "x")
        try await s.fixture.waitUntil { !m.testing }
        let result = try #require(m.testResult)
        #expect(result.passed && result.text.contains("ms"))
        m.test()
        try await s.fixture.waitUntil { s.editor.snapshot.testPasses == 2 }
        #expect(m.testResult?.passed == true)
        await m.cancel()
        #expect(!s.editor.snapshot.open)
        let reopened = try await s.open(hosts[9])
        #expect(s.editor.snapshot.testPasses == 2)
        try await parkTest(s, reopened)
        #expect(!reopened.busy)
        #expect(await reopened.save())
        #expect(!reopened.testing)
        #expect(s.editor.snapshot.test == .idle)
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.isEmpty }
        #expect(s.window.sheet == nil)
    }

    @Test func failedTestShowsTheReason() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        s.fixture.app.mockFailNext(call: MockCall.testConnection)
        m.test()
        try await s.fixture.waitUntil { m.testResult != nil }
        let result = try #require(m.testResult)
        #expect(!result.passed)
        #expect(!result.text.isEmpty)
        #expect(!m.testing)
        #expect(s.editor.snapshot.testPasses == 0)
    }

    @Test func onlyThePanelOfTheFormIsDrawn() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        s.frame.orderFront(nil)
        func drawn() -> [Bool] {
            guard let sheet = s.frame.attachedSheet, sheet.isVisible, let frame = sheet.contentView?.superview else { return [] }
            return [sheet.backgroundColor.alphaComponent > 0, sheet.hasShadow]
                + frame.subviews.filter { $0 is NSVisualEffectView }.map { !$0.isHidden }
        }
        try await s.stores.editor.open(id: nil, group: nil).get()
        s.window.sheet = .editor
        try await s.until { s.window.activeEditor != nil && drawn().count > 2 }
        #expect(!drawn().contains(true))
        let m = try #require(s.window.activeEditor)
        m.setAdvanced(true)
        try await Task.sleep(for: .milliseconds(400))
        #expect(!drawn().contains(true))
        let sheet = try #require(s.frame.attachedSheet)
        func dimmed() -> [NSView] {
            (sheet.contentView?.superview?.subviews ?? []).filter { $0.className.contains("Dimming") }
        }
        s.stores.forwards.beginNew(origin: .editor, connection: nil)
        try await s.until { sheet.attachedSheet?.isVisible == true && !dimmed().isEmpty && dimmed().allSatisfy(\.isHidden) }
        s.stores.forwards.cancelEdit()
        try await s.until { sheet.attachedSheet == nil }
        #expect(!drawn().contains(true))
        await m.addWindowsHost()
        #expect(s.window.sheet == .windowsSetup)
        try await s.until { drawn().count > 2 && !drawn().contains(false) }
    }

    @Test func aRejectedTestRevealsItsField() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        try await s.stores.editor.open(id: hosts[4], group: nil).get()
        s.window.sheet = .editor
        try await s.until { s.window.activeEditor != nil }
        let m = try #require(s.window.activeEditor)
        #expect(m.section == .basic)
        s.fixture.app.mockRejectTest()
        m.test()
        try await s.until { m.revealed?.field == .jump }
        #expect(m.advanced && m.section == .network && m.fieldError(.jump) != nil)
    }

    @Test func typingWithoutCommitCancelsTheTest() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let prompts = s.stores.prompts
        let typing: [(String, (EditorModel) -> Void)] = [
            ("host", { $0.edit(.text(.host), $0.text(.text(.host)) + "x") }),
            ("password", { $0.typePassword("x") }),
            ("proxy password", { $0.typeProxyPassword("x") }),
            ("tag", { $0.typeTag("x") }),
        ]
        for (name, change) in typing {
            let running = try await s.open(hosts[9])
            let host = s.editor.snapshot.host
            try await parkTest(s, running)
            let sent = (s.counting.passwords.count, s.counting.proxyPasswords.count)
            change(running)
            #expect((s.counting.passwords.count, s.counting.proxyPasswords.count) == sent, "\(name)")
            #expect(!running.testing, "\(name)")
            #expect(running.testResult == nil, "\(name)")
            try await s.fixture.waitUntil { prompts.snapshot.pending.isEmpty }
            #expect(s.editor.snapshot.host == host, "\(name)")
            #expect(!s.editor.snapshot.tags.contains("x"), "\(name)")

            let passed = try await s.open(hosts[9])
            try await passTest(s, passed)
            change(passed)
            #expect(passed.testResult == nil, "\(name)")
            #expect(!passed.testing, "\(name)")
        }
    }

    @Test func equivalentButDifferentPasswordIsANewValue() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        let typing: [(String, (String) -> Void, SecretBuffer)] = [
            ("password", { m.typePassword($0) }, m.password),
            ("proxy password", { m.typeProxyPassword($0) }, m.proxyPassword),
        ]
        for (name, type, buffer) in typing {
            type("\u{E9}")
            s.fixture.app.mockPromptNext(prompt: .password)
            s.editor.test()
            try await s.fixture.waitUntil { m.testing && !s.stores.prompts.snapshot.pending.isEmpty }
            type("e\u{301}")
            #expect(buffer.value.utf8.elementsEqual("e\u{301}".utf8), "\(name)")
            #expect(!m.testing, "\(name)")
            try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.isEmpty }
        }
    }

    @Test func equivalentButDifferentStartupIsANewValue() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.open(hosts[9])
        type(m, .text(.startup), "caf\u{E9}")
        try await parkTest(s, m)
        m.edit(.text(.startup), "cafe\u{301}")
        #expect(!m.testing)
        m.commit(.text(.startup))
        #expect(s.counting.state().startup.utf8.elementsEqual("cafe\u{301}".utf8))
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.isEmpty }
    }
}
