// Hosted tests of password and recovery sheets with a file saver double.
// Button traversal and returning focus rings need manual checks because keyboard navigation is a system
// preference and non-key sheets do not reliably expose the button focus loop.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

private struct NoSaver: FileSaver {
    func save(suggestedName: String, text: String) async throws -> Bool { false }
}

@MainActor @Suite(.serialized) struct SecurityHostTests {
    static let password = "test-password"

    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let delegate: AppDelegate
        let window: NSWindow

        var model: AppModel { fixture.model }

        static func make() async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.populated)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, saver: NoSaver())
            AX.enable(true)
            let window = try #require(delegate.windowController?.window)
            window.setContentSize(NSSize(width: 1500, height: 800))
            let scene = Scene(fixture: fixture, delegate: delegate, window: window)
            try await scene.until { fixture.model.screen == .shell }
            fixture.model.page = .settings
            try await scene.until { AX.find("settings-security", in: window) != nil }
            AX.press(try #require(AX.find("settings-security", in: window)))
            try await scene.until { AX.find("security-recovery-show", in: window) != nil }
            return scene
        }

        func close() {
            window.endSheets()
            window.close()
            AX.enable(false)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }

        func press(_ id: String) async throws {
            try await until { AX.find(id, in: window) != nil }
            AX.press(try #require(AX.find(id, in: window)))
        }

        func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [], in target: NSWindow? = nil) {
            (target ?? window).send(characters, keyCode: keyCode, modifiers: modifiers)
        }
    }

    private func views<T: NSView>(_ type: T.Type, in window: NSWindow) -> [T] { window.shown(type) }

    private func focused(_ window: NSWindow) -> NSTextField? {
        guard let editor = window.firstResponder as? NSTextView else { return nil }
        return editor.delegate as? NSTextField
    }

    private func type(_ text: String, in window: NSWindow) throws {
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
    }

    @Test func setPasswordThenLockAndUnlock() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.press("security-password-set")
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        let texts = AX.all(in: sheet).flatMap { [AX.name($0), AX.value($0)] }
        #expect(texts.contains(L("ui-security-set-warning")))
        #expect(AX.find("security-show-recovery", in: sheet) != nil)
        let fields = views(NSSecureTextField.self, in: sheet).sorted { $0.convert($0.bounds, to: nil).maxY > $1.convert($1.bounds, to: nil).maxY }
        #expect(fields.count == 2)
        try await s.until { focused(sheet) === fields.first }
        try type(Self.password, in: sheet)
        s.key("\t", keyCode: 48, in: sheet)
        try await s.until { focused(sheet) === fields.last }
        try type(Self.password, in: sheet)
        s.key("\t", keyCode: 48, in: sheet)
        try await s.until { focused(sheet) !== fields.last }
        try await Task.sleep(for: .milliseconds(200))
        #expect(s.fixture.app.mockCalls(call: MockCall.setPassword) == 0)
        #expect(s.window.attachedSheet === sheet)

        s.key("\r", keyCode: 36, in: sheet)
        try await s.until { s.window.attachedSheet == nil && s.model.lock.password }
        #expect(s.fixture.app.mockCalls(call: MockCall.setPassword) == 1)
        #expect(!s.model.lock.locked)

        s.key("l", keyCode: 37, modifiers: [.control, .command])
        try await s.until { s.model.screen == .locked && views(NSSecureTextField.self, in: s.window).count == 1 }
        let field = try #require(views(NSSecureTextField.self, in: s.window).first)
        _ = s.window.makeFirstResponder(field)
        try await s.until { focused(s.window) === field }
        try type(Self.password, in: s.window)
        s.key("\r", keyCode: 36)
        try await s.until { s.model.screen == .shell }
        #expect(s.model.page == .settings)
    }

    @Test func recoveryKeySheetKeyboard() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.press("security-recovery-show")
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        try await s.until { AX.find("security-recovery-word-24", in: sheet) != nil }
        let words = mockRecoveryWords().split(separator: " ").map(String.init)
        for (index, word) in words.enumerated() {
            let element = try #require(AX.find("security-recovery-word-\(index + 1)", in: sheet))
            #expect(AX.name(element) == labelCount(id: "ui-recovery-word-n", n: UInt32(index + 1)))
            #expect(AX.value(element) == word)
        }
        #expect(AX.find("security-recovery-qr", in: sheet).map(AX.name) == L("ui-recovery-qr"))

        let writes = s.fixture.app.mockCalls(call: MockCall.saveSettings)
        s.key("\r", keyCode: 36, in: sheet)
        try await Task.sleep(for: .milliseconds(200))
        #expect(s.fixture.app.mockCalls(call: MockCall.saveSettings) == writes)
        #expect(s.window.attachedSheet === sheet && !s.model.settings.snapshot.recoverySaved)

        s.key("\u{1b}", keyCode: 53, in: sheet)
        try await s.until { s.window.attachedSheet == nil }
        #expect(!s.model.settings.snapshot.recoverySaved)
    }

    @Test func theSetSheetShowsTheRecoveryKeyFirst() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.press("security-password-set")
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        try await s.until { AX.find("security-show-recovery", in: sheet) != nil }
        AX.press(try #require(AX.find("security-show-recovery", in: sheet)))
        try await s.until { s.window.attachedSheet.flatMap { AX.find("security-recovery-word-24", in: $0) } != nil }
        #expect(s.fixture.app.mockCalls(call: MockCall.setPassword) == 0)
    }
}
