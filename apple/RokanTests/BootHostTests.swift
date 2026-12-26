// Hosted tests of vault reset confirmation and recovery. An inactive host cannot rely on key-window focus
// or button shortcuts, so check the sheet's default button cell and Cancel equivalent directly.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
import Testing

@MainActor @Suite(.serialized) struct BootHostTests {
    private func present(_ fixture: Fixture) throws -> (AppDelegate, NSWindow) {
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge), saveFrame: false, reduceMotion: { false })
        return (delegate, try #require(delegate.windowController?.window))
    }

    private func key(_ characters: String, keyCode: UInt16, in window: NSWindow) {
        window.send(characters, keyCode: keyCode, menu: false)
    }

    private func button(_ identifier: String, in view: NSView?) -> NSButton? {
        var stack = [view].compactMap { $0 }
        while let view = stack.popLast() {
            if let button = view as? NSButton, button.accessibilityIdentifier() == identifier { return button }
            stack += view.subviews
        }
        return nil
    }

    @Test func resetAlertKeys() async throws {
        let fixture = try await Fixture.make(.rootMissing)
        defer { fixture.model.shutdown() }
        let (delegate, window) = try present(fixture)
        let model = fixture.model
        let confirmer = AlertConfirmer { window }
        let confirm: @MainActor (String) async -> Bool = { message in
            await confirmer.confirm(
                Confirmation(
                    title: L("ui-reset-confirm-title"), message: message, action: L("ui-reset"), cancel: L("ui-cancel"),
                    identifier: "reset"
                )
            )
        }

        model.requestReset(confirm: confirm)
        try await fixture.waitUntil { button("reset-confirm", in: window.attachedSheet?.contentView) != nil }
        let sheet = try #require(window.attachedSheet)
        #expect(sheet.defaultButtonCell == nil)
        #expect(button("reset-cancel", in: sheet.contentView)?.keyEquivalent == "\u{1b}")
        key("\r", keyCode: 36, in: sheet)
        try await Task.sleep(for: .milliseconds(200))
        #expect(window.attachedSheet === sheet)
        #expect(model.pending == .reset)
        key("\u{1b}", keyCode: 53, in: sheet)
        try await fixture.waitUntil { window.attachedSheet == nil && model.pending == nil }
        guard case .problem(.rootMissing) = model.screen else {
            Issue.record("screen is \(model.screen)")
            return
        }

        model.requestReset(confirm: confirm)
        try await fixture.waitUntil { button("reset-confirm", in: window.attachedSheet?.contentView) != nil }
        try #require(button("reset-confirm", in: window.attachedSheet?.contentView)).performClick(nil)
        try await fixture.waitUntil { model.screen == .welcome }
        withExtendedLifetime(delegate) {}
    }

    @Test func recoverFromRecoveryKey() async throws {
        let fixture = try await Fixture.make(.rootMissingRecoverable, settings: "{\"format\":1,\"welcome_done\":true}")
        defer { fixture.model.shutdown() }
        let (delegate, window) = try present(fixture)
        let model = fixture.model
        guard case .problem(.rootMissing(_, true)) = model.screen else {
            Issue.record("screen is \(model.screen)")
            return
        }
        let words = { () -> NSTextField? in
            window.contentView?.layoutSubtreeIfNeeded()
            var stack = [window.contentView].compactMap { $0 }
            while let view = stack.popLast() {
                if let field = view as? NSTextField, !(field is NSSecureTextField), field.isEditable { return field }
                stack += view.subviews
            }
            return nil
        }
        try await fixture.waitUntil { words() != nil }
        let field = try #require(words())
        _ = window.makeFirstResponder(field)
        try await fixture.waitUntil { (window.firstResponder as? NSTextView)?.delegate === field }
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText(mockRecoveryWords(), replacementRange: NSRange(location: NSNotFound, length: 0))
        try await fixture.waitUntil {
            if model.pending == nil { key("\r", keyCode: 36, in: window) }
            return model.screen == .shell
        }
        #expect(!model.lock.password && model.failure == nil)
        withExtendedLifetime(delegate) {}
    }
}
