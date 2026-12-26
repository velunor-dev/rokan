// Hosted tests of authentication sheet placement, focus and key handling.
// The sheet stays fixed during mode changes. Check the panel's backing view for final size
// and the close button's presentation frame for motion. The AX group spans both forms.
// Start the editor deployment through its model, leaving the Resume button itself untested here.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct PromptHostTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow
        let presenter: PromptPresenter

        static func make() async throws -> Scene {
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let controller = try #require(delegate.windowController)
            let scene = Scene(
                fixture: fixture, stores: stores, delegate: delegate, controller: controller,
                window: try #require(controller.window), presenter: try #require(delegate.promptPresenter)
            )
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return scene
        }

        func close() {
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }

        func status(_ id: String) -> SessionStatus? {
            stores.sessions.snapshot.sessions.first { $0.id == id }?.status
        }

        func failed(_ id: String) -> Bool {
            if case .failed? = status(id) { return true }
            return false
        }

        func prompted(_ n: Int, _ prompt: MockPrompt) async throws -> (String, NSWindow) {
            fixture.app.mockPromptNext(prompt: prompt)
            let id = stores.sessions.connect(connection: Fixture.Showcase.hosts[n])
            try await fixture.waitUntil { presenter.sheet?.sheetParent != nil }
            return (id, try #require(presenter.sheet))
        }

        func gone() async throws {
            try await fixture.waitUntil { presenter.sheet == nil && window.attachedSheet == nil }
        }
    }

    private func key(_ characters: String, keyCode: UInt16, in window: NSWindow) {
        window.send(characters, keyCode: keyCode, menu: false)
    }

    @Test func editorModeResize() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.stores.editor.open(id: nil, group: nil).get()
        s.controller.state.sheet = .editor
        try await s.fixture.waitUntil { s.window.attachedSheet != nil && s.controller.state.activeEditor != nil }
        let sheet = try #require(s.window.attachedSheet)
        let model = try #require(s.controller.state.activeEditor)
        let settings = s.fixture.model.settings
        let metrics = settings.theme.metrics
        AX.enable(true)
        defer { AX.enable(false) }
        try await s.fixture.waitUntil { AX.find("editor-close", in: sheet) != nil }
        let close = try #require(AX.find("editor-close", in: sheet))
        let simple = min(CGFloat(metrics.editorSimpleWidth), s.controller.state.size.width)
        try await s.fixture.frames(3, in: sheet, sourceLocation: #_sourceLocation)
        let surface = try #require(sheet.contentView?.subviews.first { abs($0.frame.width - simple) < 1 })
        func frame() -> CGRect { sheet.convertToScreen(surface.convert(surface.bounds, to: nil)) }
        let initial = frame()
        let advanced = CGSize(width: min(CGFloat(metrics.editorAdvancedWidth), s.controller.state.size.width),
                              height: min(CGFloat(metrics.editorAdvancedHeight), s.controller.state.size.height * 0.85))
        for reduce in [false, true] {
            try await settings.setReduceMotion(reduce ? .on : .off)
            try await s.fixture.frames(2, in: sheet, sourceLocation: #_sourceLocation)
            for on in [true, false] {
                let start = AX.frame(close)
                var positions = [CGRect]()
                let write = model.setAdvanced(on)
                let deadline = CACurrentMediaTime() + 0.4
                while CACurrentMediaTime() < deadline {
                    try await Task.sleep(for: .milliseconds(5))
                    positions.append(AX.frame(close))
                }
                await write.value
                let target = on ? advanced : initial.size
                #expect(abs(frame().width - target.width) <= 1)
                #expect(abs(frame().height - target.height) <= 1)
                #expect(abs(frame().maxY - initial.maxY) <= 1)
                #expect(abs(frame().midX - initial.midX) <= 1)
                let end = AX.frame(close)
                #expect(positions.allSatisfy { abs($0.midY - start.midY) <= 1 })
                #expect(positions.contains { abs($0.midX - start.midX) > 1 && abs($0.midX - end.midX) > 1 } == !reduce)
            }
        }
        s.controller.state.sheet = nil
        try await s.gone()
    }

    @Test func promptOverEditorSheet() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let editor = s.stores.editor
        try await editor.open(id: Fixture.Showcase.hosts[6], group: nil).get()
        let row = try #require(editor.snapshot.deployments.first { $0.status.action == .resume })
        s.controller.state.sheet = .editor
        try await s.fixture.waitUntil { s.window.attachedSheet != nil }
        let editorSheet = try #require(s.window.attachedSheet)

        s.fixture.app.mockPromptNext(prompt: .password)
        let model = EditorModel(
            editor: editor, hosts: s.stores.hosts, keys: s.stores.keys, window: s.controller.state, app: s.fixture.model,
            confirmer: AlertConfirmer { s.window }
        )
        let resume = Task { await model.deploy(row, .resume) }
        try await s.fixture.waitUntil { s.presenter.sheet != nil && editorSheet.attachedSheet === s.presenter.sheet }
        #expect(s.presenter.parent === editorSheet)

        let prompt = try #require(s.stores.prompts.snapshot.pending.first)
        s.stores.prompts.answerPassword(id: prompt.id, password: "1")
        await resume.value
        #expect(model.error(.deployment(row.id)) == nil)
        try await s.fixture.waitUntil { s.presenter.sheet == nil && editorSheet.attachedSheet == nil }
        #expect(s.window.attachedSheet === editorSheet)
        #expect(s.controller.state.sheet == .editor)
        #expect(editor.snapshot.open)
        let updated = try #require(editor.snapshot.deployments.first { $0.id == row.id })
        #expect(updated.status != row.status)
        #expect(updated.status.action != .resume)

        s.controller.state.sheet = nil
        try await s.gone()
    }

    @Test func parentCloseMovesPrompt() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let cover = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        cover.isReleasedWhenClosed = false
        s.window.beginSheet(cover, completionHandler: nil)
        try await s.fixture.waitUntil { s.window.attachedSheet === cover }
        let (id, sheet) = try await s.prompted(4, .password)
        #expect(s.presenter.parent === cover)
        #expect(cover.attachedSheet === sheet)

        cover.close()
        #expect(s.presenter.parent === s.window)
        try await s.fixture.waitUntil {
            s.presenter.parent === s.window && s.window.attachedSheet === s.presenter.sheet && s.presenter.sheet?.isVisible == true
        }
        #expect(s.presenter.sheet !== sheet)
        #expect(s.stores.prompts.snapshot.pending.count == 1)
        let prompt = try #require(s.stores.prompts.snapshot.pending.first)
        s.stores.prompts.answerPassword(id: prompt.id, password: nil)
        try await s.gone()
        try await s.fixture.waitUntil { s.failed(id) }
    }

    @Test func promptOnSettings() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.fixture.model.page = .settings
        let (id, sheet) = try await s.prompted(4, .password)
        #expect(s.presenter.parent === s.window)
        #expect(s.window.attachedSheet === sheet)
        let prompt = try #require(s.stores.prompts.snapshot.pending.first)
        s.stores.prompts.answerPassword(id: prompt.id, password: nil)
        try await s.gone()
        try await s.fixture.waitUntil { s.failed(id) }
    }

    @Test func sudoFocusAndEscape() async throws {
        let s = try await Scene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let host = Fixture.Showcase.hosts[14]
        s.stores.sessions.connect(connection: host)
        let monitor = s.stores.monitor
        monitor.claim(UUID().uuidString, connection: host)
        try await s.fixture.waitUntil(seconds: 8) { monitor.agent(connection: host)?.state == .denied }
        try await monitor.installAgent(connection: host)
        try await s.fixture.waitUntil { s.presenter.sheet?.firstResponder is NSTextView }
        let sheet = try #require(s.presenter.sheet)
        #expect(AX.find("prompt-password", in: sheet) != nil)
        #expect(AX.texts(in: sheet).contains(L("prompt-sudo-note")))
        key("\u{1b}", keyCode: 53, in: sheet)
        try await s.gone()
        try await s.fixture.waitUntil { monitor.agent(connection: host)?.state == .denied }
    }

    @Test func wrongSudoPasswordRefocusesTheField() async throws {
        let s = try await Scene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let prompt = RokanCore.PromptView(id: 99, connection: "host", name: "db", kind: .sudo(user: "deploy", action: .uninstall, wrong: true))
        let body = PromptBody(prompt: prompt, store: s.stores.prompts, more: nil, maxHeight: 600)
            .environment(s.fixture.model.settings)
        let sheet = NSWindow(contentViewController: NSHostingController(rootView: body))
        s.window.beginSheet(sheet, completionHandler: nil)
        defer { s.window.endSheet(sheet) }
        try await s.fixture.waitUntil { sheet.firstResponder is NSTextView && AX.find("prompt-password-error", in: sheet) != nil }
    }

    @Test func keys() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (submitted, password) = try await s.prompted(4, .password)
        try await s.fixture.waitUntil { password.firstResponder is NSTextView }
        key("\r", keyCode: 36, in: password)
        try await s.gone()
        try await s.fixture.waitUntil { s.status(submitted) == .connected }

        let (cancelled, again) = try await s.prompted(8, .password)
        key("\u{1b}", keyCode: 53, in: again)
        try await s.gone()
        try await s.fixture.waitUntil { s.failed(cancelled) }

        let (refused, hostKey) = try await s.prompted(0, .hostKey)
        key("\r", keyCode: 36, in: hostKey)
        try await Task.sleep(for: .milliseconds(300))
        #expect(s.presenter.sheet === hostKey)
        #expect(s.stores.prompts.snapshot.pending.count == 1)
        #expect(s.status(refused) == .connecting)
        key("\u{1b}", keyCode: 53, in: hostKey)
        try await s.gone()
        try await s.fixture.waitUntil { s.failed(refused) }
    }
}
