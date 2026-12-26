// Terminal flood stress tests for tsan.sh need visible windows for real display-link ticks.
// xcodebuild usually leaves the host app inactive, where MotionPolicy drops panes to 1-2 frames a second and every
// wait for a new frame takes most of a second, so the panes are pinned to the focused rate once they are visible.
// The views' own motion observers can still drop them back if the window's key or occlusion state changes, so the
// panes of one step are flooded and awaited together rather than one after another, each step allowing two
// background frame intervals.
// Wait for both an active flood and a new drawn generation. Share a deadline and stop floods even on failure
// to isolate subsequent tests. Inject text handling because an input method can compose plain letters.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanTerminal
import Testing

private struct TimedOut: Error {}

@MainActor @Suite(.serialized) struct TerminalStressTests {
    @MainActor private final class Scene {
        let fixture: Fixture
        let sessions: Sessions
        let deadline = ContinuousClock.now + .seconds(10)
        var ids: [String] = []
        var views: [TerminalView] = []
        var window: NSWindow?

        init(fixture: Fixture) {
            self.fixture = fixture
            sessions = fixture.app.sessions()
        }

        var app: RokanCore.App { fixture.app }

        func until(seconds: Double = 2, _ condition: @MainActor () -> Bool) async throws {
            let limit = min(ContinuousClock.now + .seconds(seconds), deadline)
            let ready = try await Fixture.poll(until: limit, condition)
            if !ready { throw TimedOut() }
        }

        func flood(_ indices: Int...) async throws {
            let drawn = indices.map { views[$0].drawnGeneration }
            for index in indices { #expect(app.mockFlood(session: ids[index], seconds: 0)) }
            try await until { self.app.mockFloods() >= indices.count && self.advanced(indices, drawn) }
        }

        func drawing(_ indices: Int...) async throws {
            let drawn = indices.map { views[$0].drawnGeneration }
            try await until { self.advanced(indices, drawn) }
        }

        private func advanced(_ indices: [Int], _ drawn: [UInt64]) -> Bool {
            zip(indices, drawn).allSatisfy { views[$0].drawnGeneration > $1 }
        }

        func type(_ text: String, into view: TerminalView) {
            view.textInputHandler = { [unowned view] event in
                view.insertText(event.characters ?? "", replacementRange: NSRange(location: NSNotFound, length: 0))
            }
            view.keyDown(with: NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window?.windowNumber ?? 0, context: nil,
                characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: 7
            )!)
        }

        func teardown() {
            for id in ids { sessions.closeSession(session: id) }
            for view in views { view.close() }
            fixture.model.shutdown()
        }

        func checkedTeardown() async throws {
            for id in ids { sessions.closeSession(session: id) }
            try await until { self.app.mockFloods() == 0 }
            let wakers = views.map(\.waker)
            for view in views { view.close() }
            let calls = views.map(\.calls)
            for waker in wakers { waker?.fire() }
            for view in views { type("z", into: view) }
            try await Task.sleep(for: .milliseconds(200))
            #expect(views.map(\.calls) == calls)
            #expect(views.allSatisfy { $0.pump.isPaused && !$0.pump.active })
            fixture.model.shutdown()
        }
    }

    private func stress(panes: Int, _ body: (Scene) async throws -> Void) async throws {
        let s = Scene(fixture: try await Fixture.make(Fixture.populated))
        do {
            s.ids = [s.sessions.openLocal()]
            while s.ids.count < panes {
                s.ids.append(try s.sessions.split(session: s.ids[s.ids.count - 1], axis: .horizontal, before: false))
            }
            try await s.until {
                s.ids.allSatisfy { id in s.sessions.state().sessions.first { $0.id == id }?.status == .connected }
            }
            let width = 1200 / CGFloat(panes)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1200, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSView()
            s.window = window
            for (index, id) in s.ids.enumerated() {
                let session = try #require(s.sessions.state().sessions.first { $0.id == id })
                let view = TerminalView(sessions: s.sessions, session: session, settings: s.fixture.model.settings, registry: ShortcutRegistry())
                view.frame = NSRect(x: CGFloat(index) * width, y: 0, width: width, height: 500)
                window.contentView!.addSubview(view)
                s.views.append(view)
            }
            window.makeKeyAndOrderFront(nil)
            try await s.until { s.views.allSatisfy { !$0.pump.isPaused } }
            for view in s.views { view.pump.motion = .focused }
            try await body(s)
            try await s.checkedTeardown()
        } catch {
            s.teardown()
            throw error
        }
    }

    @Test func floodWhileResizing() async throws {
        try await stress(panes: 1) { s in
            let view = s.views[0]
            try await s.flood(0)
            try await s.drawing(0)
            let start = ContinuousClock.now
            var step = 0
            while ContinuousClock.now - start < .seconds(3) {
                step += 1
                view.setFrameSize(NSSize(width: 400 + CGFloat(step % 7) * 101, height: 200 + CGFloat(step % 5) * 71))
                try await Task.sleep(for: .milliseconds(50))
            }
            try await s.drawing(0)
            try await s.until { view.drawnCols == Int(view.grid.cols) && view.rowLayers.count == Int(view.grid.rows) }
            #expect(view.lastResize?.cols == view.grid.cols && view.lastResize?.rows == view.grid.rows)
        }
    }

    @Test func floodWhileClosingSplit() async throws {
        try await stress(panes: 2) { s in
            try await s.flood(0)
            try await s.flood(1)
            try await s.drawing(0)
            try await s.drawing(1)
            try await Task.sleep(for: .seconds(1))
            s.sessions.closeSession(session: s.ids[1])
            try await s.until { !s.views[1].pump.active && s.views[1].pump.isPaused }
            try await s.until { s.app.mockFloods() == 1 }
            try await s.drawing(0)
        }
    }

    @Test func threeSplitsFlood() async throws {
        try await stress(panes: 3) { s in
            try await s.flood(0, 1, 2)
            try await s.drawing(0, 1, 2)
            let drawn = s.views.map(\.drawnGeneration)
            try await Task.sleep(for: .seconds(3))
            #expect(zip(s.views, drawn).allSatisfy { $0.drawnGeneration > $1 })
            try await s.drawing(0, 1, 2)
        }
    }

    @Test func neighbourStaysResponsive() async throws {
        try await stress(panes: 2) { s in
            let quiet = s.views[1]
            try await s.flood(0)
            try await s.drawing(0)
            s.type("x", into: quiet)
            try await s.until(seconds: 1) { (quiet.accessibilityValue() as? String)?.hasPrefix("x") == true }
            try await s.drawing(0)
        }
    }
}
