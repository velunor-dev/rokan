// Tests forwarding rules in the connection editor. A pending password prompt holds a start in progress
// so competing edits can be exercised before the save settles.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct EditorForwardsTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let window = WindowState()

        var forwards: ForwardsStore { stores.forwards }

        func model(_ connection: String?) -> EditorForwardsModel {
            EditorForwardsModel(connection: connection, store: forwards)
        }

        func editor(_ id: String?) async throws -> EditorModel {
            try await stores.editor.open(id: id, group: nil).get()
            window.sheet = .editor
            return EditorModel(
                editor: stores.editor, hosts: stores.hosts, keys: stores.keys, window: window, app: fixture.model,
                confirmer: AnsweringConfirmer(true)
            )
        }
    }

    private let host = Fixture.Showcase.hosts[6]
    private let admin = Fixture.Showcase.forwards[5]
    private let dev = Fixture.Showcase.forwards[6]

    private func scene() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { !stores.forwards.snapshot.loading && stores.hosts.snapshot.total == Fixture.Showcase.total }
        return Scene(fixture: fixture, stores: stores)
    }

    @Test func theNavigationCountsTheForwards() async throws {
        let s = try await scene()
        let editor = try await s.editor(host)
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        AX.enable(true)
        defer { AX.enable(false); s.fixture.close(frame) }
        frame.contentView = NSHostingView(
            rootView: EditorAdvanced(model: editor, focus: false).environment(s.fixture.model.settings).environment(s.window).environment(s.forwards)
        )
        try await s.fixture.waitUntil(laying: frame.contentView) { AX.find("editor-section-forwards", in: frame).map(AX.value) == "2" }
    }

    private func row(_ model: EditorForwardsModel, _ id: String) -> ForwardRow? {
        model.rows.first { $0.id == id }
    }

    @Test(arguments: [(false, false), (true, false), (true, true)])
    func forwardsFollowTheEditedConnection(saved: Bool, running: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let editor = try await s.editor(saved ? host : nil)
        let model = s.model(s.stores.editor.snapshot.id)
        #expect(model.saved == saved)
        guard saved else {
            #expect(model.rows.isEmpty)
            return
        }
        #expect(model.rows.allSatisfy { $0.connection == host })
        #expect(row(model, dev)?.autoStart == false)
        if running {
            #expect(await s.forwards.start(dev).message == nil)
            try await s.fixture.waitUntil { row(model, dev)?.state == .running }
        }
        s.forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: nil, connection: Fixture.Showcase.hosts[0]))
        #expect(!s.forwards.snapshot.rows.contains { $0.connection == host })
        #expect(model.rows.map(\.id).sorted() == [admin, dev].sorted())
        await model.setAutoStart(dev, true)
        #expect(!s.forwards.snapshot.rows.contains { $0.id == dev })
        #expect(model.error == nil)
        #expect(row(model, dev)?.autoStart == true)
        #expect(s.forwards.forwards.input(id: dev)?.autoStart == true)
        if running { #expect(row(model, dev)?.state == .running) }
        #expect(s.stores.editor.snapshot.dirty == false)
        #expect(editor.dirty == false)
        let id = running ? dev : admin
        await model.setAutoStart(id, false)
        #expect(row(model, id)?.autoStart == false)
        if running { #expect(row(model, dev)?.state == .running) }
        #expect(s.stores.editor.snapshot.dirty == false)
        guard !running else { return }
        #expect(await s.forwards.delete(dev).message == nil)
        #expect(row(model, dev) == nil)
        await model.setAutoStart(dev, true)
        #expect(model.error == L("forward-not-found"))
        #expect(model.rows.map(\.id) == [admin])
    }

    @Test(arguments: [false, true]) func pendingAutoStartBlocksTogglesAndEdits(failSave: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = s.model(host)
        let prompts = s.stores.prompts
        s.fixture.app.mockPromptNext(prompt: .password)
        let start = Task { await s.forwards.start(dev) }
        try await s.fixture.waitUntil { !prompts.snapshot.pending.isEmpty && row(model, dev)?.state == .starting }

        if failSave { s.fixture.app.mockFailNext(call: MockCall.saveForward) }
        let held = Task { await model.setAutoStart(dev, true) }
        try await s.fixture.waitUntil { model.saving }
        await model.setAutoStart(admin, false)
        #expect(model.saving)
        #expect(row(model, admin)?.autoStart == true)
        model.edit(dev)
        #expect(s.forwards.editing == nil)

        prompts.answerPassword(id: try #require(prompts.snapshot.pending.first).id, password: nil)
        try await s.fixture.waitUntil { !model.saving }
        await held.value
        _ = await start.value
        if failSave {
            let error = try #require(model.error)
            #expect(!error.isEmpty)
            #expect(row(model, dev)?.autoStart == false)
            #expect(row(model, admin)?.autoStart == true)
            await model.setAutoStart(dev, true)
        }
        #expect(model.error == nil)
        model.edit(dev)
        #expect(s.forwards.editing?.id == dev)
        #expect(s.forwards.editing?.input.autoStart == true)
    }

    @Test(arguments: [false, true])
    func addingForwardsPreservesTheConnectionDraft(cancel: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let editor = try await s.editor(host)
        editor.edit(.text(.notes), "unsaved")
        let model = s.model(s.stores.editor.snapshot.id)
        model.add()
        #expect(s.forwards.editing?.origin == .editor)
        if cancel {
            s.forwards.cancelEdit()
            #expect(s.forwards.editing == nil)
            #expect(editor.text(.text(.notes)) == "unsaved")
            #expect(editor.dirty)
            #expect(s.stores.editor.snapshot.open && s.window.sheet == .editor)
            return
        }
        let sheet = ForwardSheetModel(store: s.forwards) { _, _ in false }
        sheet.change {
            $0.name = "Metrics"
            $0.port = "9100"
            $0.targetHost = "127.0.0.1"
            $0.targetPort = "9100"
        }
        #expect(await sheet.save().value)
        #expect(s.forwards.editing == nil)
        let added = try #require(model.rows.first { $0.name == "Metrics" })
        #expect(added.connection == host)
        #expect(model.rows.count == 3)
    }
}
