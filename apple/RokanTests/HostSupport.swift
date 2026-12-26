// Shared waits, key routing and view lookup for app-hosted tests. Preserve the caller's source location
// on timeout. Use display ticks when a run-loop turn might precede SwiftUI layout.
// Route key equivalents through the window before the menu. Use digits for typing to avoid composition.
@testable import Rokan
import AppKit
import QuartzCore
import RokanTerminal
import Testing

@MainActor private final class Ticks: NSObject {
    private(set) var count = 0

    @objc func tick(_ link: CADisplayLink) {
        count += 1
    }
}

@MainActor protocol HostScene {
    var fixture: Fixture { get }
    var delegate: AppDelegate { get }
    var window: NSWindow { get }
    var waitView: NSView? { get }
}

extension HostScene {
    var waitView: NSView? { nil }

    func until(
        seconds: Int = 2, _ condition: @MainActor () -> Bool, sourceLocation: SourceLocation = #_sourceLocation
    ) async throws {
        try await fixture.until(seconds: seconds, laying: waitView, condition, sourceLocation: sourceLocation)
    }

    func frames(_ count: Int, in target: NSWindow? = nil, sourceLocation: SourceLocation = #_sourceLocation) async throws {
        try await fixture.frames(count, in: target ?? window, sourceLocation: sourceLocation)
    }

    func element(
        _ id: String, in target: NSWindow? = nil, seconds: Int = 2, sourceLocation: SourceLocation = #_sourceLocation
    ) async throws -> NSObject {
        let target = target ?? window
        try await until(seconds: seconds, { AX.find(id, in: target) != nil }, sourceLocation: sourceLocation)
        return try #require(AX.find(id, in: target))
    }

    func value(_ id: String) -> String? { AX.find(id, in: window).map(AX.value) }

    func calls(_ call: String) -> UInt32 { fixture.app.mockCalls(call: call) }

    func close() {
        if let sheet = window.attachedSheet { window.endSheet(sheet) }
        window.close()
        AX.enable(false)
        withExtendedLifetime(delegate) { fixture.model.shutdown() }
    }
}

extension Fixture {
    func until(
        seconds: Int = 2, laying view: NSView? = nil, _ condition: @MainActor () -> Bool, sourceLocation: SourceLocation
    ) async throws {
        do {
            try await waitUntil(seconds: seconds) {
                view?.layoutSubtreeIfNeeded()
                return condition()
            }
        } catch {
            Issue.record("timed out", sourceLocation: sourceLocation)
            throw error
        }
    }

    func frames(_ count: Int, in window: NSWindow, sourceLocation: SourceLocation) async throws {
        let ticks = Ticks()
        let link = try #require(window.contentView).displayLink(target: ticks, selector: #selector(Ticks.tick(_:)))
        link.add(to: .main, forMode: .common)
        defer { link.invalidate() }
        try await until({ ticks.count >= count }, sourceLocation: sourceLocation)
    }
}

extension NSWindow {
    func keyEvent(
        _ characters: String, _ ignoring: String? = nil, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = []
    ) -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: ignoring ?? characters, isARepeat: false, keyCode: keyCode
        )!
    }

    @discardableResult func send(
        _ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [], menu: Bool = true, first: Bool = true
    ) -> Bool {
        let event = keyEvent(characters, keyCode: keyCode, modifiers: modifiers)
        if performKeyEquivalent(with: event) || menu && NSApp.mainMenu!.performKeyEquivalent(with: event) { return true }
        if first { sendEvent(event) }
        return false
    }

    func type(_ digits: String) {
        for digit in digits {
            let code: [Character: UInt16] = ["0": 29, "1": 18, "2": 19, "3": 20, "4": 21, "5": 23, "6": 22, "7": 26, "8": 28, "9": 25]
            send(String(digit), keyCode: code[digit]!)
        }
    }

    var actionMenu: NSView? {
        shown(NSView.self).first { $0.accessibilityRole() == .menu }
    }

    var menuRows: [NSView] {
        actionMenu?.subviews.filter { $0.isAccessibilityElement() && $0.accessibilityRole() == .menuItem } ?? []
    }

    func shown<T: NSView>(_ type: T.Type) -> [T] {
        contentView?.layoutSubtreeIfNeeded()
        var found: [T] = []
        var stack = [contentView].compactMap { $0 }
        while let view = stack.popLast() {
            if let view = view as? T, !view.isHiddenOrHasHiddenAncestor { found.append(view) }
            stack += view.subviews
        }
        return found
    }

    func shown(_ id: String) -> [NSView] {
        shown(NSView.self).filter { $0.accessibilityIdentifier() == id }
    }

    func terminal() -> TerminalView? {
        contentView?.layoutSubtreeIfNeeded()
        var stack = [contentView].compactMap { $0 }
        while let view = stack.popLast() {
            if let terminal = view as? TerminalView { return terminal }
            stack += view.subviews
        }
        return nil
    }

    func endSheets() {
        var sheets: [NSWindow] = []
        var top = self
        while let next = top.attachedSheet {
            sheets.append(next)
            top = next
        }
        for sheet in sheets.reversed() { sheet.sheetParent?.endSheet(sheet) }
    }
}
