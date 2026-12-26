// Tests lock callbacks, credential handling and stale editor replies over the mock backend.
// Check Copy and Cut through validation only because invoking NSTextView's actions writes the general
// pasteboard. Exercise recovery word transfers with a private pasteboard.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct LockTests {
    private let password = "test-password"

    @Test func coalescedLockAndUnlockStillRevokeWindowState() async throws {
        let fixture = try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        let generation = model.lockGeneration
        var events: [String] = []
        model.onReady { events.append("ready") }
        model.onLock { events.append("lock") }
        model.onUnlock { events.append("unlock") }
        fixture.lockUnseen(unlockWith: password)
        #expect(model.screen == .shell && !model.lockedNow)
        model.syncLock()
        #expect(model.lockGeneration == generation + 1)
        #expect(events == ["ready", "unlock", "lock", "unlock"])
    }

    @Test func theLockedScreenShowsOnlyCountsInTheStatusBar() async throws {
        let (fixture, stores) = try await Fixture.stores(.locked)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { fixture.model.screen == .locked }
        let host = TestStatusHost()
        defer { host.close() }
        let page = LockPage(model: fixture.model)
            .environment(fixture.model.settings).environment(stores.sessions)
            .environment(stores.forwards).environment(stores.activity)
        host.present(NSHostingView(rootView: page))
        let texts = host.texts
        #expect(texts.contains(L("ui-status-sessions", ["n": String(stores.sessions.snapshot.sessions.count)])))
        #expect(texts.contains(L("ui-status-forwards", ["n": String(stores.forwards.snapshot.running)])))
        #expect(texts.contains(labelCount(id: "ui-lock-notifications", n: stores.activity.snapshot.unreadAlerts)))
    }

    @Test func theUnlockFormSendsOnlyWhatItMay() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        let derived = { app.mockCalls(call: MockCall.deriveRoot) }
        let page = LockModel()
        page.unlock(model)
        try await Task.sleep(for: .milliseconds(50))
        #expect(derived() == 0)

        #expect(app.mockHold(call: MockCall.deriveRoot))
        page.password.value = password
        page.unlock(model)
        #expect(page.password.value.isEmpty)
        try await fixture.waitUntil { model.lock.unlocking }
        page.password.value = password
        page.unlock(model)
        try await Task.sleep(for: .milliseconds(50))
        #expect(derived() == 1)
        #expect(app.mockRelease(call: MockCall.deriveRoot))
        try await fixture.waitUntil { !model.lock.locked }

        await model.lockApp()
        for _ in 0..<3 { await model.unlock(password: "wrong") }
        try await fixture.waitUntil { model.lock.waiting }
        #expect(model.lock.error != nil)
        let before = derived()
        page.password.value = password
        page.unlock(model)
        try await Task.sleep(for: .milliseconds(50))
        #expect(derived() == before)
        #expect(model.lock.locked)
    }

    @Test func theResetFormChecksTheNewPassword() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        let page = LockModel()
        page.show(forgot: true)
        page.words.value = mockRecoveryWords()
        page.reset(model)
        #expect(page.problem == L("ui-lock-password-empty"))
        page.newPassword.value = "new-password"
        page.repeated.value = "other-password"
        page.reset(model)
        #expect(page.problem == L("ui-lock-password-mismatch"))
        #expect(page.newPassword.value.isEmpty && page.repeated.value.isEmpty)
        #expect(page.words.value == mockRecoveryWords())
        try await Task.sleep(for: .milliseconds(50))
        #expect(app.mockCalls(call: MockCall.resetPassword) == 0)

        page.newPassword.value = "new-password"
        page.repeated.value = "new-password"
        page.reset(model)
        #expect(page.problem == nil)
        try await fixture.waitUntil { app.mockCalls(call: MockCall.resetPassword) == 1 }
        page.show(forgot: false)
        #expect(!page.forgot && page.words.value.isEmpty)
    }

    @Test func anEditorAnsweringAfterALockShowsNoSheet() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        try await fixture.app.setPassword(current: nil, newPassword: password)
        let editor = stores.editor
        let window = WindowState()
        let actions = HostActions(
            model: model, pins: model.pins, hosts: stores.hosts, editor: editor, keys: stores.keys, settings: model.settings,
            window: window, status: window.overviewStatus,
            confirmer: AlertConfirmer { nil }, pasteboard: SystemPasteboard(name: .init("rokan-test-unused"))
        )
        for call in [MockCall.connection, MockCall.connections] {
            let entered = try fixture.holdNext(call)
            let opening = Task {
                if call == MockCall.connection {
                    _ = await window.open(host: Fixture.Showcase.hosts[2], hosts: stores.hosts, editor: editor, app: model)
                } else {
                    await actions.newConnection()
                }
            }
            try await fixture.waitUntil { fixture.app.mockCalls(call: call) > entered }
            await model.lockApp()
            try await fixture.waitUntil { model.lock.locked }
            await model.unlock(password: password)
            try await fixture.waitUntil { !model.lock.locked }
            #expect(fixture.app.mockRelease(call: call))
            await opening.value
            #expect(window.sheet == nil, "open \(call)")
        }
    }

    @Test func theWaitingLineCountsDroppedConnections() {
        let dropped = [SessionView.sample("a", .ssh(connection: "c-a", name: "web-a"), .disconnected(reason: "web-a closed")), SessionView.sample("b", .ssh(connection: "c-b", name: "web-b"), .reconnecting(attempt: 1, inSecs: 5)), SessionView.sample("c", .ssh(connection: "c-c", name: "web-c"), .connected)]
        let line = LockModel.waiting(sessions: dropped, forwards: [])
        #expect(line == labelCount(id: "ui-lock-waiting-n", n: 2))
        #expect(line?.contains("web") == false)
        #expect(LockModel.waiting(sessions: [SessionView.sample("c", .ssh(connection: "c-c", name: "web-c"), .connected)], forwards: []) == nil)
        #expect(LockModel.waiting(sessions: [], forwards: []) == nil)
    }

    @Test func theRecoveryWordsFieldLetsNothingOut() throws {
        let field = SealedField()
        let editor = try #require(field.cell?.fieldEditor(for: field))
        #expect(editor is SealedEditor && editor.isFieldEditor)
        let board = NSPasteboard(name: NSPasteboard.Name("rokan-test-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        board.clearContents()
        board.setString("pasted", forType: .string)
        editor.string = mockRecoveryWords()
        editor.selectAll(nil)
        #expect(!editor.writeSelection(to: board, types: editor.writablePasteboardTypes))
        #expect(!editor.writeSelection(to: board, type: .string))
        #expect(board.string(forType: .string) == "pasted")
        for action in [#selector(NSText.copy(_:)), #selector(NSText.cut(_:))] {
            let item = NSMenuItem(title: "", action: action, keyEquivalent: "")
            #expect(!editor.validateMenuItem(item))
            #expect(!editor.validateUserInterfaceItem(item))
        }
        #expect(editor.readSelection(from: board))
        #expect(editor.string == "pasted")
    }
}
