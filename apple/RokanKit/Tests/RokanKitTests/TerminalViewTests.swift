// Offscreen TerminalView tests for drawing, wake delivery and input isolation. InputTests and TerminalLinkTests
// share the scene. The display link cannot run offscreen, so drive ticks manually and simulate key-window changes.
// Keep the main queue blocked during rebind to exercise an old C callback before its queued wake is delivered.
import AppKit
import Carbon.HIToolbox
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
import Testing

@MainActor struct TerminalViewTests {
    @MainActor final class Clock {
        var now: TimeInterval = 100
    }

    final class KeyWindow: NSWindow {
        var key = false

        override var isKeyWindow: Bool {
            key
        }
    }

    @MainActor struct Scene {
        let fixture: Fixture
        let sessions: Sessions
        let id: String
        let view: TerminalView
        let window: KeyWindow
        let clock: Clock

        var settings: SettingsStore { fixture.model.settings }

        var lines: [String] {
            (view.accessibilityValue() as? String ?? "").components(separatedBy: "\n")
        }

        var contents: [AnyObject?] {
            view.rowLayers.map { $0.contents as AnyObject? }
        }

        func tick(after seconds: TimeInterval = 0.05) {
            clock.now += seconds
            view.pump.tick(now: clock.now)
        }

        func feed(_ text: String) {
            #expect(fixture.app.mockFeed(session: id, bytes: Data(text.utf8)))
        }

        func frame() -> RokanFrame? {
            view.handle?.withFrame { $0.pointee }
        }

        func session() -> SessionView? {
            sessions.state().sessions.first { $0.id == id }
        }

        func drain() async {
            await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
        }

        func idle() async throws {
            try await fixture.waitUntil {
                tick(after: 2)
                return !view.pump.active
            }
        }

        func key(_ text: String) -> NSEvent {
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: 0
            )!
        }

        func exitAndReconnect() async throws -> SessionView {
            let old = try #require(session()).generation
            #expect(fixture.app.mockExit(session: id))
            try await fixture.waitUntil {
                if case .exited = session()?.status { return true }
                return false
            }
            try sessions.reconnect(session: id)
            try await fixture.waitUntil { session()?.generation == old + 1 && session()?.status == .connected }
            return try #require(session())
        }

        func close() {
            view.close()
            fixture.model.shutdown()
        }
    }

    static func scene(ssh: Bool = false) async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.populated)
        let sessions = fixture.app.sessions()
        let id = ssh ? sessions.connect(connection: try await fixture.firstConnectionID) : sessions.openLocal()
        try await fixture.waitUntil { sessions.state().sessions.first { $0.id == id }?.status == .connected }
        let session = try #require(sessions.state().sessions.first { $0.id == id })
        let view = TerminalView(sessions: sessions, session: session, settings: fixture.model.settings, registry: ShortcutRegistry())
        view.reduceMotion = { false }
        let window = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSView()
        view.frame = NSRect(x: 0, y: 0, width: 800, height: 480)
        window.contentView!.addSubview(view)
        let clock = Clock()
        view.pump.now = { clock.now }
        let scene = Scene(fixture: fixture, sessions: sessions, id: id, view: view, window: window, clock: clock)
        scene.tick()
        return scene
    }

    @Test func drawsOnlyNewerRows() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("one\r\ntwo")
        s.tick()
        let before = s.contents
        s.feed("!")
        s.tick()
        #expect(s.lines.prefix(2) == ["one", "two!"])
        #expect(s.contents[0] === before[0])
        #expect(s.contents[1] !== before[1])
    }

    @Test func failedRasterKeepsDrawnState() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("one")
        s.tick()
        let (generation, grid, before) = (s.view.drawnGeneration, s.view.rowLayers.count, s.contents)
        let screen = s.view.colorSpace
        s.view.colorSpace = CGColorSpace(name: CGColorSpace.extendedSRGB)!
        s.feed("two")
        let font = s.view.font
        s.view.setFrameSize(NSSize(width: font.cellWidth * 60 + 2 * s.view.padding, height: font.cellHeight * 10 + 2 * s.view.padding))
        s.tick()
        #expect(s.view.drawnGeneration == generation)
        #expect(s.view.rowLayers.count == grid)
        #expect(s.contents.elementsEqual(before) { $0 === $1 })
        #expect(s.lines.first == "one")
        s.view.colorSpace = screen
        s.tick()
        #expect(s.view.drawnGeneration > generation)
        #expect(s.view.rowLayers.count == 10)
        #expect(s.lines.first == "onetwo")
    }

    @Test func resizeSendsGrid() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        let font = s.view.font
        s.view.setFrameSize(NSSize(width: font.cellWidth * 100 + 2 * s.view.padding, height: font.cellHeight * 30 + 2 * s.view.padding))
        #expect(s.view.grid == (100, 30))
        s.tick()
        let frame = try #require(s.frame())
        #expect(frame.cols == 100)
        #expect(frame.rows == 30)
    }

    @Test func fontChangeRegrids() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("text")
        s.tick()
        let grid = s.view.grid
        let small = s.view.font.cellWidth
        let before = s.contents
        try await s.settings.setTerminalFontSize(20)
        try await s.fixture.waitUntil { s.view.font.cellWidth > small }
        #expect(s.view.grid.cols < grid.cols)
        #expect(s.view.grid.rows < grid.rows)
        s.tick()
        let font = s.view.font
        #expect(s.view.lastResize == TerminalView.Resize(
            cols: s.view.grid.cols, rows: s.view.grid.rows,
            cellWidth: UInt16((font.cellWidth * font.scale).rounded()), cellHeight: UInt16((font.cellHeight * font.scale).rounded())
        ))
        s.tick()
        let frame = try #require(s.frame())
        #expect((frame.cols, frame.rows) == s.view.grid)
        #expect(s.view.rowLayers.count == Int(frame.rows))
        #expect(zip(s.contents, before).allSatisfy { $0 !== $1 })

        let resized = s.view.grid
        let large = s.contents
        let generation = s.view.drawnGeneration
        try await s.settings.setTerminalFont("No Such Font")
        await s.drain()
        #expect(s.view.font.family == "JetBrains Mono")
        let fallback = TerminalFont(family: "JetBrains Mono", size: 20, scale: font.scale)
        #expect(s.view.font.cellWidth == fallback.cellWidth)
        #expect(s.view.font.cellHeight == fallback.cellHeight)
        #expect(s.view.grid == resized)
        #expect(try #require(s.frame()).generation == generation)
        s.tick()
        #expect(zip(s.contents, large).allSatisfy { $0 !== $1 })
    }

    @Test func uiScaleKeepsTerminalFont() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        let cellWidth = s.view.font.cellWidth
        let padding = s.view.padding
        try await s.settings.setUiScale(150)
        try await s.fixture.waitUntil { s.view.padding > padding }
        #expect(s.view.font.cellWidth == cellWidth)
        #expect(s.view.padding == s.settings.theme.spacing(1))
    }

    @Test func closedSessionKeepsLastImage() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("keep")
        let calls = s.view.calls
        s.view.keyDown(with: s.key("a"))
        #expect(s.view.calls == calls + 1)
        try await s.fixture.waitUntil {
            s.tick()
            return s.lines.first == "keepa"
        }
        let before = s.contents
        s.sessions.closeSession(session: s.id)
        try await s.fixture.waitUntil {
            s.tick()
            return !s.view.pump.active
        }
        #expect(s.view.pump.isPaused)
        #expect(zip(s.contents, before).allSatisfy { $0 === $1 })
        #expect(s.lines.first == "keepa")
        #expect(s.view.releases == 1)
        let closed = s.view.calls
        s.view.keyDown(with: s.key("b"))
        s.tick()
        #expect(s.view.calls == closed)
    }

    @Test func idleViewLearnsOfClose() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("keep")
        try await s.idle()
        #expect(s.lines.first == "keep")
        let before = s.contents
        s.sessions.closeSession(session: s.id)
        try await s.fixture.waitUntil { s.view.handle == nil }
        #expect(s.view.waker == nil)
        #expect(s.view.pump.isPaused)
        let calls = s.view.calls
        s.view.keyDown(with: s.key("b"))
        s.view.keyDown(with: s.keyEvent(.keyDown, "\u{3}", ignoring: "c", .control, code: 8))
        #expect(s.view.calls == calls)
        #expect(s.contents.elementsEqual(before) { $0 === $1 })
        #expect(s.lines.first == "keep")
    }

    @Test func rebindOnNewGeneration() async throws {
        let s = try await Self.scene(ssh: true)
        defer { s.close() }
        let generation = s.view.generation
        let session = try await s.exitAndReconnect()
        #expect(session.generation == generation + 1)
        s.view.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        s.view.pressedKeys[8] = s.keyEvent(.keyDown, "\u{3}", ignoring: "c", .control, code: 8)
        s.view.rebind(session)
        #expect(!s.view.hasMarkedText())
        #expect(s.view.markedLayer.isHidden)
        #expect(s.view.pressedKeys.isEmpty)
        #expect(s.view.generation == session.generation)
        #expect(s.view.drawnGeneration == 0)
        #expect(s.view.releases == 1)
        s.feed("new")
        try await s.fixture.waitUntil {
            s.tick()
            return s.lines.contains { $0.contains("new") }
        }
        s.view.rebind(session)
        #expect(s.view.releases == 1)
    }

    @Test func idlePausesAndWakes() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        #expect(s.view.pump.active)
        try await s.idle()
        s.feed("x")
        await s.drain()
        try await s.fixture.waitUntil { s.view.pump.active }
        s.tick()
        #expect(s.lines.first == "x")
    }

    @Test func staleWakeIgnored() async throws {
        let s = try await Self.scene(ssh: true)
        defer { s.close() }
        let old = try #require(s.view.waker)
        s.view.rebind(try await s.exitAndReconnect())
        try await s.idle()
        old.fire()
        await s.drain()
        #expect(!s.view.pump.active)
        try #require(s.view.waker).fire()
        await s.drain()
        #expect(s.view.pump.active)
    }

    @Test func disconnectedCursorStopsBlinking() async throws {
        let s = try await Self.scene(ssh: true)
        defer { s.close() }
        s.window.key = true
        #expect(s.window.makeFirstResponder(s.view))
        s.feed("\u{1b}[1 q")
        s.tick()
        var session = try #require(s.session())
        session.status = .disconnected(reason: "offline")
        s.view.rebind(session)
        s.tick(after: 0.9)
        #expect(s.view.cursorLayer.opacity == 1)
        #expect(s.view.alphaValue < 1)
        session.status = .connected
        s.view.rebind(session)
        #expect(s.view.alphaValue == 1)
    }

    @Test func cursorBlink() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.window.key = true
        #expect(s.window.makeFirstResponder(s.view))
        s.feed("\u{1b}[1 q")
        s.tick()
        let start = s.clock.now
        let rows = s.contents
        let opacity = { (offset: TimeInterval) -> Float in
            s.clock.now = start + offset
            s.view.pump.tick(now: s.clock.now)
            return s.view.cursorLayer.opacity
        }
        #expect(try #require(s.frame()).cursor.blinking == 1)
        #expect(opacity(0.3) == 1)
        #expect(opacity(0.9) == 0)
        #expect(opacity(1.5) == 1)
        #expect(opacity(2.1) == 0)
        #expect(s.contents.elementsEqual(rows) { $0 === $1 })

        s.feed("\u{1b}[2 q")
        s.tick()
        #expect(try #require(s.frame()).cursor.blinking == 0)
        let steady = s.clock.now
        s.clock.now = steady + 0.9
        s.view.pump.tick(now: s.clock.now)
        #expect(s.view.cursorLayer.opacity == 1)

        s.view.reduceMotion = { true }
        s.feed("\u{1b}[1 q")
        s.tick()
        let reduced = s.clock.now
        s.clock.now = reduced + 0.9
        s.view.pump.tick(now: s.clock.now)
        #expect(s.view.cursorLayer.opacity == 1)
    }

    @Test func onDrawnOnlyForNewGenerations() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        var drawn = 0
        s.view.onDrawn = { _ in drawn += 1 }
        s.feed("x")
        s.tick()
        #expect(drawn == 1)
        #expect(s.window.makeFirstResponder(s.view))
        s.tick()
        #expect(drawn == 1)
        s.feed("y")
        s.tick()
        #expect(drawn == 2)
    }

    @Test func onDrawnReportsOrderedPhases() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        var phases: [FramePhases] = []
        s.view.onDrawn = { phases.append($0) }
        let before = CACurrentMediaTime()
        s.feed("x")
        s.tick()
        let p = try #require(phases.first)
        #expect(phases.count == 1)
        #expect(before <= p.start && p.start <= p.acquired && p.acquired <= p.laidOut)
        #expect(p.laidOut <= p.rasterized && p.rasterized <= p.committed && p.committed <= CACurrentMediaTime())
        #expect(p.committed > p.start)
    }

    @Test func accessibilityFromDrawnFrame() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        #expect(s.view.accessibilityRole() == .textArea)
        #expect(s.view.accessibilityIdentifier() == "terminal-\(s.id)")
        #expect(s.view.accessibilityLabel() == s.session()?.title)
        s.feed("abc")
        s.tick()
        #expect(s.lines.first == "abc")
        s.feed("def")
        #expect(s.lines.first == "abc")
    }

    private static func pixels(_ image: CGImage) -> [[Int]] {
        let space = CGColorSpace(name: CGColorSpace.sRGB)!
        var bytes = [UInt8](repeating: 0, count: image.width * image.height * 4)
        let info = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        bytes.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8,
                bytesPerRow: image.width * 4, space: space, bitmapInfo: info
            )!
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        }
        return stride(from: 0, to: bytes.count, by: 4).map { offset in (0..<3).map { Int(bytes[offset + $0]) } }
    }

    private static func srgb(_ value: UInt32) -> [Int] {
        [Int(value >> 16 & 0xFF), Int(value >> 8 & 0xFF), Int(value & 0xFF)]
    }

    private static func srgb(_ color: CGColor?) -> [Int]? {
        color.flatMap { NSColor(cgColor: $0)?.usingColorSpace(.sRGB) }.map { color in
            [color.redComponent, color.greenComponent, color.blueComponent].map { Int(($0 * 255).rounded()) }
        }
    }

    private static func near(_ a: [Int], _ b: [Int]) -> Bool {
        zip(a, b).allSatisfy { abs($0 - $1) <= 40 }
    }

    @Test func blockCursorDrawsOwnedGlyph() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.window.key = true
        #expect(s.window.makeFirstResponder(s.view))
        s.feed("ab\r")
        s.tick()
        let frame = try #require(s.frame())
        #expect(frame.cursor.col == 0)
        let cursor = Self.srgb(frame.cursor_color)
        let onGlyph = try #require(s.view.cursorLayer.contents as AnyObject?) as! CGImage
        let ink = Self.pixels(onGlyph).filter { !Self.near($0, cursor) }
        #expect(!ink.isEmpty)
        #expect(ink.contains { Self.near($0, Self.srgb(frame.background)) })
        #expect(onGlyph.width == Int((s.view.font.cellWidth * s.view.font.scale).rounded()))
        s.feed("\u{1b}[6G")
        s.tick()
        let onBlank = try #require(s.view.cursorLayer.contents as AnyObject?) as! CGImage
        #expect(Self.pixels(onBlank).allSatisfy { Self.near($0, cursor) })
    }

    @Test func gridFloors() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        let font = s.view.font
        s.view.setFrameSize(NSSize(width: font.cellWidth * 10.99 + 2 * s.view.padding, height: font.cellHeight * 5.99 + 2 * s.view.padding))
        #expect(s.view.grid == (10, 5))
    }

    @Test func paddingFollowsFrameBackground() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("x")
        s.tick()
        let before = try #require(s.frame()).background
        #expect(Self.srgb(s.view.layer?.backgroundColor).map { Self.near($0, Self.srgb(before)) } == true)
        s.feed("\u{1b}]11;rgb:ff/00/00\u{1b}\\")
        s.tick()
        #expect(try #require(s.frame()).background == 0xFF0000)
        #expect(Self.srgb(s.view.layer?.backgroundColor).map { Self.near($0, [255, 0, 0]) } == true)
    }

    @Test func blinkSuppressed() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        let post = { (name: Notification.Name) in NotificationCenter.default.post(name: name, object: s.window) }
        #expect(s.window.makeFirstResponder(s.view))
        s.feed("\u{1b}[1 q")
        s.tick()
        #expect(try #require(s.frame()).cursor.blinking == 1)
        let opacity = { (offset: TimeInterval) -> Float in
            s.tick(after: offset)
            return s.view.cursorLayer.opacity
        }
        #expect(opacity(0.9) == 1)
        #expect(opacity(0.6) == 1)
        #expect(!s.view.pump.blinking)

        s.window.key = true
        post(NSWindow.didBecomeKeyNotification)
        s.tick()
        #expect(opacity(0.9) == 0)
        #expect(s.view.pump.blinking)

        s.feed("\u{1b}[?25l")
        s.tick()
        #expect(s.view.cursorLayer.isHidden)
        #expect(!s.view.pump.blinking)
        #expect(opacity(0.9) == 1)

        s.feed("\u{1b}[?25h")
        s.tick()
        #expect(opacity(0.9) == 0)
        post(NSWindow.didChangeOcclusionStateNotification)
        #expect(!s.view.pump.visible)
        #expect(s.view.cursorLayer.opacity == 1)
    }

    @Test func blinkIdleCost() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.window.key = true
        #expect(s.window.makeFirstResponder(s.view))
        s.feed("\u{1b}[1 q")
        s.tick()
        let start = s.clock.now
        let opacities = [0.3, 0.9, 1.5].map { offset -> Float in
            s.clock.now = start + offset
            s.view.pump.tick(now: s.clock.now)
            return s.view.cursorLayer.opacity
        }
        #expect(opacities == [1, 0, 1])
        #expect(s.view.pump.blinking)
        #expect(s.view.pump.active)
        #expect(s.view.pump.frameRate.maximum <= 10)
        s.view.pump.motion = .unfocused
        #expect(s.view.pump.frameRate.maximum == 2)
        s.view.pump.resume()
        #expect(s.view.pump.frameRate.maximum == 2)
        s.view.pump.motion = .hidden
        #expect(s.view.pump.isPaused)
    }

    @Test func titleRefreshSameGeneration() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        let generation = s.view.generation
        s.feed("\u{1b}]0;renamed\u{7}")
        try await s.fixture.waitUntil { s.session()?.title == "renamed" }
        let session = try #require(s.session())
        #expect(session.generation == generation)
        s.view.rebind(session)
        #expect(s.view.accessibilityLabel() == "renamed")
    }

    @Test func oldWakerCallbackPath() async throws {
        let s = try await Self.scene(ssh: true)
        defer { s.close() }
        try await s.idle()
        let old = try #require(s.view.waker)
        let generation = s.view.generation
        #expect(s.fixture.app.mockExit(session: s.id))
        try Self.spin {
            if case .exited = s.session()?.status { return true }
            return false
        }
        try Self.spin { old.isPending }
        try s.sessions.reconnect(session: s.id)
        try Self.spin { s.session()?.generation == generation + 1 && s.session()?.status == .connected }
        s.view.rebind(try #require(s.session()))
        try #require(s.view.waker !== old)
        s.tick()
        s.tick(after: 2)
        #expect(!s.view.pump.active)
        await s.drain()
        #expect(!old.isPending)
        #expect(!s.view.pump.active)
    }

    @Test func inputAfterCoreCloseBeforeWake() async throws {
        let s = try await Self.scene()
        defer { s.close() }
        s.feed("keep")
        try await s.idle()
        let raw = try #require(s.view.handle).raw
        let old = try #require(s.view.waker)
        s.sessions.closeSession(session: s.id)
        try Self.spin { rokan_term_is_closed(raw) }
        try Self.spin { old.isPending }
        let (calls, probes) = (s.view.calls, s.view.probes)
        s.view.keyDown(with: s.key("b"))
        s.view.keyDown(with: s.keyEvent(.keyDown, "\u{3}", ignoring: "c", .control, code: 8))
        #expect(s.view.calls == calls)
        #expect(s.view.probes > probes)
        #expect(s.view.handle == nil)
        await s.drain()
        #expect(s.view.calls == calls)
        #expect(s.lines.first == "keep")
    }

    @Test func aLockedViewTakesNoInput() async throws {
        let s = try await Self.scene()
        let pasteboard = NSPasteboard(name: .init("rokan-test-locked-input"))
        let info = DragInfo([URL(fileURLWithPath: "/tmp/dropped.txt") as NSURL])
        let (open, confirm) = (TerminalLinks.open, TerminalLinks.confirm)
        var opened: [URL] = []
        TerminalLinks.open = { opened.append($0) }
        TerminalLinks.confirm = { _, _ in true }
        defer {
            (TerminalLinks.open, TerminalLinks.confirm) = (open, confirm)
            pasteboard.releaseGlobally()
            info.draggingPasteboard.releaseGlobally()
            s.close()
        }
        pasteboard.clearContents()
        pasteboard.setString("pasted", forType: .string)
        s.view.pasteboard = pasteboard
        let attachments = RecordingAttachments()
        attachments.taking = true
        s.view.attachments = attachments
        s.feed("\u{1b}]8;;https://example.com\u{7}link\u{1b}]8;;\u{7}\r\nab cd")
        s.tick()
        s.drag(from: (0.25, 1.5), to: (1.75, 1.5))
        _ = s.outbound()
        s.view.inputLocked = { true }
        #expect(s.press("x", code: kVK_ANSI_X).isEmpty)
        s.view.sendText("typed")
        s.view.copy(nil)
        s.view.paste(nil)
        s.click(col: 1.5, row: 0.5, .command)
        #expect(s.view.draggingEntered(info) == [])
        #expect(!s.view.performDragOperation(info))
        s.feed("\u{1b}[?1000h")
        s.click(col: 1.5, row: 1.5)
        #expect(s.outbound().isEmpty)
        #expect(pasteboard.string(forType: .string) == "pasted")
        #expect(opened.isEmpty)
        #expect(attachments.asked.isEmpty && attachments.taken.isEmpty)
        s.view.inputLocked = { false }
        s.click(col: 1.5, row: 1.5)
        #expect(!s.outbound().isEmpty)
    }

    private static func spin(_ condition: () -> Bool) throws {
        let deadline = ContinuousClock.now + .seconds(2)
        while !condition() {
            guard ContinuousClock.now < deadline else { throw Fixture.TimedOut() }
            usleep(2000)
        }
    }
}
