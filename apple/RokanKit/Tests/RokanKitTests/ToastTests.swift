import AppKit
@testable import RokanViews
import RokanCore
import RokanKit
import SwiftUI
import Testing

@MainActor @Suite struct ToastTests {
    @MainActor private final class Scene {
        let fixture: Fixture
        let toasts = Toasts()
        let clock = ManualClock()
        let window: NSWindow
        let pasteboard: SystemPasteboard
        var pointed = false
        private var elapsed = Duration.zero

        init() async throws {
            fixture = try await Fixture.make(Fixture.showcase)
            window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 900, height: 600), styleMask: .borderless, backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.orderFrontRegardless()
            pasteboard = SystemPasteboard(name: .init(UUID().uuidString)) { [toasts] in toasts.copied($0) }
            toasts.clock = clock
            let start = ContinuousClock.now
            toasts.now = { [weak self] in start + (self?.elapsed ?? .zero) }
            toasts.pointed = { [weak self] in self?.pointed == true }
            toasts.attach(to: window, settings: fixture.model.settings)
        }

        func pass(_ seconds: Double) async throws {
            for _ in 0..<Int((seconds * 10).rounded()) {
                try await fixture.waitUntil { self.clock.waiting > 0 }
                step()
                await Task.yield()
            }
        }

        func step(_ duration: Duration = .milliseconds(100)) {
            elapsed += duration
            clock.advance(by: duration)
        }

        func close() {
            NSPasteboard(name: pasteboard.name).releaseGlobally()
            window.close()
            fixture.model.shutdown()
        }
    }

    @Test func aCopyShowsAMessageThatTheNextReplacesAndTimeRemoves() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.pasteboard.copy("secret")
        #expect(s.toasts.text == L("ui-ai-copied"))
        s.toasts.show("First")
        let clear = s.pasteboard.copyLocal("secret")
        #expect(s.toasts.text == L("ui-ai-copied"))
        clear()
        s.toasts.show("Second")
        #expect(s.toasts.text == "Second")
        try await s.pass(3.4)
        #expect(s.toasts.text == "Second")
        try await s.fixture.waitUntil {
            s.step()
            return s.toasts.panel == nil
        }
        #expect(s.toasts.text == nil)
    }

    @Test func thePointerHoldsTheMessageAndItLeavesTwoSecondsAfter() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show("Hidden")
        try await s.pass(2.5)
        s.pointed = true
        try await s.pass(20)
        #expect(s.toasts.text == "Hidden")
        s.pointed = false
        try await s.pass(1.8)
        #expect(s.toasts.text == "Hidden")
        try await s.fixture.waitUntil {
            s.step()
            return s.toasts.text == nil
        }
    }

    @Test func aGlanceDoesNotShortenALongMessage() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show(String(repeating: "x", count: 100))
        try await s.pass(1)
        s.pointed = true
        try await s.pass(1)
        s.pointed = false
        try await s.pass(6.8)
        #expect(s.toasts.text != nil)
        try await s.pass(0.4)
        #expect(s.toasts.text == nil)
    }

    @Test func sleepCountsAndAHiddenWindowEndsTheMessage() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show("Asleep")
        try await s.fixture.waitUntil { s.clock.waiting == 1 }
        s.step(.seconds(60))
        try await s.fixture.waitUntil { s.toasts.text == nil }
        s.toasts.show("Hidden")
        s.window.orderOut(nil)
        try await s.fixture.waitUntil {
            s.step()
            return s.toasts.text == nil && s.toasts.panel == nil
        }
        s.window.orderFrontRegardless()
        #expect(s.toasts.panel == nil)
        s.toasts.show("Locked")
        s.toasts.clear()
        #expect(s.toasts.text == nil && s.toasts.panel == nil)
    }

    @Test func onlyTheVisibleBubbleHoldsTheMessage() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show("OK")
        let panel = try #require(s.toasts.panel)
        try await s.fixture.waitUntil {
            panel.contentView?.layoutSubtreeIfNeeded()
            return !s.toasts.bubble.isEmpty
        }
        #expect(s.toasts.bubble.width < 120)
    }

    @Test func aFailedCopySaysSoEvenFromAButton() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.copied(false)
        #expect(s.toasts.text == L("ui-cloud-copy-failed") && s.toasts.failed)
        s.toasts.show("Second")
        #expect(!s.toasts.failed)
        let mark = CopyMark()
        mark.run("copy", clock: ManualClock()) { s.toasts.copied(false) }
        #expect(mark.id == nil && s.toasts.failed)
        s.toasts.copied(true)
        #expect(s.toasts.text == L("ui-ai-copied") && !s.toasts.failed)
    }

    @Test func theMessageSitsOverTheTopmostSheetAndTakesNeitherFocusNorClicks() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show("Hidden")
        let panel = try #require(s.toasts.panel)
        #expect(panel.parent === s.window)
        #expect(panel.ignoresMouseEvents && !panel.canBecomeKey && !panel.canBecomeMain)
        #expect(panel.frame.minY == s.window.frame.minY && panel.frame.width == s.window.frame.width)
        try await s.fixture.waitUntil {
            panel.contentView?.layoutSubtreeIfNeeded()
            return !s.toasts.bubble.isEmpty
        }
        #expect(abs(s.toasts.bubble.midX - panel.frame.width / 2) < 1)
        #expect(s.toasts.bubble.maxY < panel.frame.height)
        let sheet = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 200), styleMask: .titled, backing: .buffered, defer: false)
        sheet.isReleasedWhenClosed = false
        s.window.beginSheet(sheet) { _ in }
        try await s.fixture.waitUntil {
            s.step()
            return panel.parent === sheet
        }
        s.window.endSheet(sheet)
        s.toasts.show("After")
        #expect(panel.parent === s.window)
    }

    @Test func aLongMessageStaysInsideTheWindow() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.toasts.show(String(repeating: "long message ", count: 16))
        let panel = try #require(s.toasts.panel)
        try await s.fixture.waitUntil {
            panel.contentView?.layoutSubtreeIfNeeded()
            return !s.toasts.bubble.isEmpty
        }
        panel.updateConstraintsIfNeeded()
        panel.displayIfNeeded()
        try await s.pass(0.2)
        #expect(panel.frame.minY == s.window.frame.minY && panel.frame.height <= s.window.frame.height)
        #expect(s.toasts.bubble.minY > 0 && s.toasts.bubble.maxY < panel.frame.height)
    }

    @Test func anIconButtonThatCopiesShowsACheckMarkInstead() async throws {
        let s = try await Scene()
        defer { s.close() }
        AX.enable(true)
        defer { AX.enable(false) }
        let clock = ManualClock()
        let button = IconButton(icon: .copy, boxed: true, labelID: "ui-menu-copy", identifier: "copy") { s.pasteboard.copy("secret") }
        s.window.contentView = NSHostingView(rootView: button.environment(s.fixture.model.settings).environment(\.clock, clock))
        func state() -> String? { AX.find("copy", in: s.window).map(AX.value) }
        try await s.fixture.waitUntil { state() == "" }
        AX.press(try #require(AX.find("copy", in: s.window)))
        try await s.fixture.waitUntil { state() == L("ui-ai-copied") && clock.waiting == 1 }
        #expect(s.toasts.text == nil)
        clock.advance(by: .milliseconds(1200))
        try await s.fixture.waitUntil { state() == "" }
    }

    @Test func onlyFullMotionMovesTheMessage() async throws {
        let s = try await Scene()
        defer { s.close() }
        let tokens = s.fixture.model.settings.theme.motion
        #expect(ToastView.rise(Motion(tokens: tokens, policy: .focused, reduceMotion: false)) == CGFloat(tokens.offset))
        #expect(ToastView.rise(Motion(tokens: tokens, policy: .focused, reduceMotion: true)) == 0)
        #expect(ToastView.rise(Motion(tokens: tokens, policy: .unfocused, reduceMotion: false)) == 0)
    }
}
