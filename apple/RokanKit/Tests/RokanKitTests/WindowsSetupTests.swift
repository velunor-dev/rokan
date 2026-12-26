// The dialog that adds a Windows computer, over the mock core. What a pasted text means is tested in the core.
// The dialog clips its content, which the frames of its elements do not show, so the test of the footer looks at the
// colour of the lower edge of the primary button.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct WindowsSetupTests {
    private static let line = "li@192.168.1.40:22 SHA256:TlXanakcMvRniYeplmhLLJ1G0MTb9X2BEPF4izNYqkA"

    private func scene(info: String = "") async throws -> StoreScene {
        let s = try await StoreScene.make()
        try await s.setup.open(group: nil).get()
        if !info.isEmpty { s.setup.update { $0.setInfo(text: info) } }
        s.window.sheet = .windowsSetup
        s.show(WindowsSetupSheet())
        try await s.until { s.element("windows-setup-copy") != nil }
        return s
    }

    @Test(arguments: [nil, Fixture.Showcase.hosts[0]]) func theEntryIsOnlyInNewConnections(id: String?) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let group = try #require(s.stores.hosts.snapshot.groups.first?.id)
        try await s.stores.editor.open(id: id, group: id == nil ? group : nil).get()
        s.window.sheet = .editor
        s.show(EditorSheet(maxHeight: 800, maxWidth: 900))
        try await s.until { s.element("editor-save") != nil }
        guard id == nil else {
            #expect(s.element("editor-windows") == nil)
            return
        }
        s.stores.editor.setText(field: .host, value: "10.9.9.9")
        try await s.press("editor-windows")
        try await s.until { s.window.sheet == .windowsSetup }
        #expect(s.confirmer.asked.map(\.identifier) == ["editor-discard"])
        #expect(s.setup.snapshot.group == group && !s.stores.editor.snapshot.open)
    }

    @Test(arguments: ["simple", "advanced", "tested"]) func theFooterOfANewConnectionIsWhole(form: String) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        try await s.stores.editor.open(id: nil, group: nil).get()
        for (field, value) in [(EditorField.host, "10.9.9.9"), (.user, "li")] { s.stores.editor.setText(field: field, value: value) }
        s.stores.editor.setAuth(auth: [.password])
        s.stores.editor.setPassword(password: "pw")
        s.window.sheet = .editor
        s.show(EditorSheet(maxHeight: 800, maxWidth: 900))
        try await s.press(form == "advanced" ? "editor-mode-advanced" : "editor-mode-simple")
        if form == "tested" {
            try await s.press("editor-test")
            try await s.until { s.element("editor-test-result") != nil }
        }
        try await s.until {
            guard s.window.activeEditor?.advanced == (form == "advanced"), let button = s.element("editor-save-connect").map(AX.frame),
                  let entry = s.element("editor-windows").map(AX.frame), form == "advanced" || entry.minY >= button.maxY else { return false }
            return try! s.color(at: NSPoint(x: button.midX, y: button.minY + 1)).redComponent > 0.8
        }
    }

    @Test func reopeningShowsTheSameCommand() async throws {
        let s = try await scene()
        defer { s.close() }
        let command = s.setup.snapshot.command
        try await s.press("windows-setup-copy")
        #expect(!command.isEmpty && s.pasteboard.copied == [command])
        try await s.press("windows-setup-cancel")
        try await s.until { s.window.sheet == nil }
        try await s.setup.open(group: nil).get()
        #expect(s.setup.snapshot.command == command)
    }

    @Test func pastedLinesKeepTheirBreaks() async throws {
        let s = try await scene()
        defer { s.close() }
        let field = try #require(s.info)
        #expect(s.frame.makeFirstResponder(field))
        let editor = try #require(field.currentEditor() as? NSTextView)
        let board = NSPasteboard(name: .init("rokan-test-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        board.clearContents()
        board.setString("Ready:\n\nli@192.16\n8.1.40:22 SHA256:TlXanakcMvRniYepl\nmhLLJ1G0MTb9X2BEPF4izNYqkA\n", forType: .string)
        #expect(editor.readSelection(from: board, type: .string))
        try await s.until { s.setup.snapshot.info == Self.line }
        #expect(s.setup.snapshot.name == "192.168.1.40")
        try await s.until { field.stringValue == Self.line }
    }

    @Test func errorsStandUnderTheirField() async throws {
        let s = try await scene()
        defer { s.close() }
        try await s.type("70000", into: "windows-setup-port")
        try await s.until { s.element("windows-setup-port-error") != nil }
        #expect(s.element("windows-setup-info-error") == nil)
        try await s.type("22", into: "windows-setup-port")
        try await s.press("windows-setup-save")
        try await s.until { s.element("windows-setup-info-error") != nil && s.info?.currentEditor() != nil }
        #expect(s.element("windows-setup-port-error") == nil && s.window.sheet == .windowsSetup)
        try #require(s.info?.currentEditor() as? NSTextView).insertText("li", replacementRange: NSRange(location: NSNotFound, length: 0))
        try await s.until { s.element("windows-setup-info-error") == nil }
    }

    @Test func anyAddressShowsTheWarning() async throws {
        let s = try await scene()
        defer { s.close() }
        #expect(s.element("windows-setup-any-warning") == nil)
        s.setup.update { $0.setSource(source: .any) }
        try await s.until { s.element("windows-setup-any-warning") != nil }
        #expect(s.setup.snapshot.command.hasSuffix("-From any"))
    }

    @Test func busyLocksTheForm() async throws {
        let s = try await scene(info: Self.line)
        defer { s.close() }
        #expect(s.fixture.app.mockHold(call: MockCall.testConnection))
        try await s.press("windows-setup-connect")
        try await s.until { s.setup.snapshot.busy != nil && s.element("windows-setup-connect").map(AX.enabled) == false }
        #expect(AX.elements("windows-setup-connect", in: s.frame).count == 1)
        for id in ["windows-setup-save", "windows-setup-copy", "windows-setup-source", "windows-setup-group", "windows-setup-agent"] {
            #expect(s.element(id).map(AX.enabled) == false, "\(id)")
        }
        #expect(s.info?.isEditable == false)
        try await s.press("windows-setup-cancel")
        try await s.until { s.window.sheet == nil }
        #expect(!s.setup.snapshot.open && s.fixture.app.mockCalls(call: MockCall.saveConnection) == 0)
    }

    @Test func savingAndConnectingOpensATerminal() async throws {
        let s = try await scene(info: Self.line)
        defer { s.close() }
        try await s.press("windows-setup-connect")
        try await s.until { s.window.sheet == nil && !s.stores.sessions.snapshot.sessions.isEmpty }
        let host = try #require(s.stores.hosts.commandTargets().first { $0.name == "192.168.1.40" })
        #expect(s.stores.sessions.snapshot.sessions.contains { if case .ssh(host.id, _) = $0.target { true } else { false } })
        #expect(s.fixture.model.page == .terminal)
    }

    @Test func aGroupThatAKeyCoversIsAskedAbout() async throws {
        let s = try await scene(info: Self.line)
        defer { s.close() }
        let app = s.fixture.app
        s.setup.update { $0.setGroup(group: Fixture.Showcase.production) }
        s.confirmer.answers = [.cancel]
        try await s.press("windows-setup-save")
        try await s.until { s.confirmer.asked.count == 1 && s.element("windows-setup-save").map(AX.enabled) == true }
        #expect(s.setup.snapshot.open && app.mockCalls(call: MockCall.saveConnection) == 0)
        s.confirmer.hold()
        try await s.press("windows-setup-save")
        try await s.until { s.confirmer.waiting }
        _ = try await app.ai().createKey(
            name: "Newcomer", tier: .readOnly, desktop: .none, scope: .groups(ids: [Fixture.Showcase.production]), expiresAt: nil, secretIds: []
        )
        s.confirmer.release()
        try await s.until { s.window.sheet == nil }
        #expect(s.confirmer.asked.map(\.identifier) == ["ai-move", "ai-move", "ai-move"])
        #expect(s.confirmer.asked.map { $0.message.contains("Newcomer") } == [false, false, true])
        #expect(app.mockCalls(call: MockCall.saveConnection) == 1)
    }
}

private extension StoreScene {
    var setup: WindowsSetupStore { fixture.model.windowsSetup }
    var info: NSTextField? {
        hosting.testDescendants.lazy.compactMap { $0 as? NSTextField }.first { $0.accessibilityIdentifier() == "windows-setup-info" }
    }
}
