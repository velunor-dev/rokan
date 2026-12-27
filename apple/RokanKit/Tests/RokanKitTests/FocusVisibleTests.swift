// Events go to FocusVisible by hand, since a local event monitor hears only what the application takes from its queue.
import AppKit
import Carbon.HIToolbox
import RokanCore
@testable import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct FocusVisibleTests {
    private final class Control: NSView {
        override var acceptsFirstResponder: Bool { true }
    }

    private func window(_ view: NSView = NSView()) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 400, height: 300), styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        return window
    }

    private func key(_ character: Int, _ code: Int, _ modifiers: NSEvent.ModifierFlags = [], in window: NSWindow) {
        let text = String(UnicodeScalar(character)!)
        FocusVisible.shared.note(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: UInt16(code)
        )!)
    }

    private func click(in window: NSWindow) {
        FocusVisible.shared.note(NSEvent.mouseEvent(
            with: .leftMouseDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
            eventNumber: 0, clickCount: 1, pressure: 1
        )!)
    }

    @Test func tabShowsTheRingUntilAClick() {
        let window = window()
        defer { window.close() }
        #expect(!FocusVisible.shared.shows(in: window))
        for (character, code) in [(NSTabCharacter, kVK_Tab), (NSBackTabCharacter, kVK_Tab)] {
            key(character, code, in: window)
            #expect(FocusVisible.shared.shown && FocusVisible.shared.shows(in: window))
            key(0x20, kVK_Space, in: window)
            #expect(FocusVisible.shared.shown)
            click(in: window)
            #expect(!FocusVisible.shared.shown && !FocusVisible.shared.shows(in: window))
        }
        let others: [(Int, Int, NSEvent.ModifierFlags)] = [
            (0x61, kVK_ANSI_A, []), (NSCarriageReturnCharacter, kVK_Return, []), (NSDownArrowFunctionKey, kVK_DownArrow, []),
            (NSHomeFunctionKey, kVK_Home, []), (NSTabCharacter, kVK_Tab, .control),
        ]
        for (character, code, modifiers) in others {
            key(character, code, modifiers, in: window)
            #expect(!FocusVisible.shared.shown)
        }
    }

    @Test func typingIsNoNavigation() {
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 100, height: 20))
        let text = NSTextView(frame: NSRect(x: 0, y: 30, width: 100, height: 20))
        let content = NSView()
        content.addSubview(field)
        content.addSubview(text)
        let window = window(content)
        defer { window.close() }
        for (responder, tab) in [(field, true), (text, false)] as [(NSView, Bool)] {
            #expect(window.makeFirstResponder(responder))
            key(NSLeftArrowFunctionKey, kVK_LeftArrow, in: window)
            #expect(!FocusVisible.shared.shown)
            key(NSTabCharacter, kVK_Tab, in: window)
            #expect(FocusVisible.shared.shown == tab)
            click(in: window)
        }
    }

    @Test func aNewWindowStartsWithoutTheRingAndTheOldOneKeepsIt() {
        let (first, second) = (window(), window())
        defer { first.close(); second.close() }
        key(NSTabCharacter, kVK_Tab, in: first)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: second)
        #expect(!FocusVisible.shared.shown)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: first)
        #expect(FocusVisible.shared.shown)
    }

    @Test func aSystemControlHasItsRingOnlyForTheKeyboard() {
        let content = NSView()
        let (plain, quiet) = (Control(), Control())
        quiet.focusRingType = .none
        [plain, quiet].forEach(content.addSubview)
        let window = window(content)
        defer { window.close() }
        for (view, own) in [(plain, .default), (quiet, .none)] as [(NSView, NSFocusRingType)] {
            click(in: window)
            #expect(window.makeFirstResponder(view))
            #expect(view.focusRingType == .none)
            key(NSTabCharacter, kVK_Tab, in: window)
            #expect(view.focusRingType == own)
            click(in: window)
            #expect(view.focusRingType == .none)
            #expect(window.makeFirstResponder(nil))
            #expect(view.focusRingType == own)
        }
    }

    @Test func theFocusedViewHasItsRingOnlyForTheKeyboard() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        let theme = fixture.model.settings.theme
        let hosting = NSHostingView(rootView: Color.clear.focusRing(true, theme: theme, radius: 4).padding(8))
        let window = window(hosting)
        defer { fixture.close(window) }
        let ring = theme.nsColor(.statusInfo)
        try await fixture.waitUntil {
            click(in: window)
            return !hosting.draws(ring)
        }
        try await fixture.waitUntil {
            key(NSTabCharacter, kVK_Tab, in: window)
            return hosting.draws(ring)
        }
    }

    @Test func aTextFieldIsOutlinedOnlyAfterTab() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        let settings = fixture.model.settings
        let ring = settings.theme.nsColor(.statusInfo)
        let field = TextInput("ui-retry", text: .constant("x"), identifier: "name", focusOnAppear: true)
        let hosting = NSHostingView(rootView: field.padding(8).environment(settings).environment(WindowState()))
        let window = window(hosting)
        defer { fixture.close(window) }
        try await fixture.waitUntil(laying: hosting) { window.firstResponder is NSText }
        click(in: window)
        #expect(!hosting.draws(ring))
        try await fixture.waitUntil {
            key(NSTabCharacter, kVK_Tab, in: window)
            return hosting.draws(ring)
        }
        click(in: window)
        try await fixture.waitUntil { !hosting.draws(ring) }
    }

    @Test func anOverviewRowIsOutlinedOnlyForTheKeyboard() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        s.show(OverviewPage())
        let theme = s.fixture.model.settings.theme
        func table() -> HostTableView? { s.hosting.testDescendants.lazy.compactMap { $0 as? HostTableView }.first }
        try await s.until { (table()?.numberOfRows ?? 0) > 2 }
        let table = try #require(table())
        let coordinator = try #require(table.dataSource as? HostTable.Coordinator)
        let index = try #require((0..<table.numberOfRows).first { coordinator.host(at: $0) != nil })
        #expect(s.frame.makeFirstResponder(table))
        click(in: s.frame)
        table.selectRowIndexes([index], byExtendingSelection: false)
        let row = try #require(table.rowView(atRow: index, makeIfNecessary: true))
        let ring = theme.nsColor(.statusInfo)
        #expect(!row.draws(ring))
        key(NSDownArrowFunctionKey, kVK_DownArrow, in: s.frame)
        #expect(!row.draws(ring))
        key(NSTabCharacter, kVK_Tab, in: s.frame)
        #expect(row.needsDisplay && row.draws(ring))
        click(in: s.frame)
        #expect(!row.draws(ring))
    }
}
