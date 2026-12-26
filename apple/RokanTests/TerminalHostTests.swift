// Hosted tests of terminal drawing, pane layout, input and accessible controls.
// Keep the window visible so occlusion cannot pause the display link. Mock SSH and the first tick can exceed
// the usual fixture timeout under load. Inject reduceMotion before attachment so blinking never queries NSWorkspace.
// When the host is inactive, Return cannot exercise a key sheet's shortcut. Check its default button cell too.
// Drain the close wake before replaying a stale wake or the close itself can detach the view under test.
// Acquire the AX hold only after fallible setup so failed fixtures cannot leak it.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct TerminalHostTests {
    @MainActor private final class Clock {
        var now: TimeInterval = 100
    }

    @MainActor private struct Scene {
        let fixture: Fixture
        let sessions: Sessions
        let id: String
        let view: TerminalView

        func session() -> SessionView? {
            sessions.state().sessions.first { $0.id == id }
        }

        func firstLine() -> String? {
            (view.accessibilityValue() as? String)?.components(separatedBy: "\n").first
        }

        func feed(_ text: String) {
            #expect(fixture.app.mockFeed(session: id, bytes: Data(text.utf8)))
        }

        func close() {
            view.close()
            fixture.model.shutdown()
        }
    }

    private func present(ssh: Bool = false) async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.populated)
        let sessions = fixture.app.sessions()
        let id = ssh ? sessions.connect(connection: try await fixture.firstConnectionID) : sessions.openLocal()
        try await fixture.waitUntil(seconds: 10) { sessions.state().sessions.first { $0.id == id }?.status == .connected }
        let session = try #require(sessions.state().sessions.first { $0.id == id })
        let view = TerminalView(sessions: sessions, session: session, settings: fixture.model.settings, registry: ShortcutRegistry())
        view.reduceMotion = { false }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = NSView()
        view.frame = window.contentView!.bounds
        window.contentView!.addSubview(view)
        window.makeKeyAndOrderFront(nil)
        try await fixture.waitUntil(seconds: 10) { !view.pump.isPaused }
        return Scene(fixture: fixture, sessions: sessions, id: id, view: view)
    }

    @MainActor private struct Panes: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let window: NSWindow
        let cache: TerminalViewCache
        let root: URL
        let first: String
        let second: String
        let outbound = Box<[String: String]>([:])
        let pasteboards = Box<[NSPasteboard]>([])
        let scratched = Box<[URL]>([])

        static func make() async throws -> Panes {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            let sessions = stores.sessions
            let first = sessions.connect(connection: Fixture.Showcase.hosts[0])
            let second = try #require(sessions.split(session: first, axis: .horizontal))
            let connected = { (id: String) in sessions.snapshot.sessions.first { $0.id == id }?.status == .connected }
            try await fixture.waitUntil { connected(first) && connected(second) }
            fixture.model.page = .terminal
            try await fixture.waitUntil { Self.view(second, in: window).map { window.firstResponder === $0 } == true }
            try await fixture.waitUntil { Self.view(first, in: window) != nil }
            let cache = controller.state.terminals(
                store: sessions, transfers: stores.transfers, model: fixture.model, registry: ShortcutRegistry()
            )
            #expect(cache.cached(first) === Self.view(first, in: window))
            let root = FileManager.default.temporaryDirectory.appending(path: "rokan-terminal-host-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
            let panes = Panes(
                fixture: fixture, stores: stores, delegate: delegate, window: window, cache: cache, root: root, first: first,
                second: second
            )
            let scratched = panes.scratched
            cache.drops.scratch = {
                let dir = root.appending(path: UUID().uuidString)
                #expect(fixture.app.mockLocal(path: dir.appending(path: "pasted-image.png").path, size: 4))
                scratched.value.append(dir)
                return dir
            }
            for id in [first, second] { _ = fixture.app.mockOutbound(session: id) }
            AX.enable(true)
            return panes
        }

        static func view(_ session: String, in window: NSWindow) -> TerminalView? {
            window.contentView?.layoutSubtreeIfNeeded()
            var stack = [window.contentView].compactMap { $0 }
            while let view = stack.popLast() {
                if let terminal = view as? TerminalView, terminal.sessionID == session { return terminal }
                stack += view.subviews
            }
            return nil
        }

        func close() {
            pasteboards.value.forEach { $0.releaseGlobally() }
            window.close()
            AX.enable(false)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
            try? FileManager.default.removeItem(at: root)
        }

        var transfers: TransfersStore { stores.transfers }

        func banner(_ session: String) -> NSObject? {
            AX.find("drop-banner-\(session)", in: window)
        }

        func typed(_ session: String) -> String {
            outbound.value[session, default: ""] += String(decoding: fixture.app.mockOutbound(session: session), as: UTF8.self)
            return outbound.value[session]!
        }

        func arrived(from local: String) async throws -> TransferRow {
            try await until { fixture.app.mockTransfers() == 1 && transfers.snapshot.total == 1 }
            let row = try #require(transfers.pages(nil).first)
            #expect(row.direction == .upload)
            #expect(transfers.localPath(row.id) == local)
            return row
        }
    }

    @Test func aDropOnARemotePaneUploadsAndTypesThePath() async throws {
        let s = try await Panes.make()
        defer { s.close() }
        let view = try #require(s.cache.cached(s.first))
        #expect(s.window.firstResponder === s.cache.cached(s.second))
        let local = s.root.appending(path: "a.txt").path
        #expect(s.fixture.app.mockLocal(path: local, size: 4))
        let info = DragInfo([URL(fileURLWithPath: local) as NSURL])
        s.pasteboards.value.append(info.draggingPasteboard)
        #expect(view.draggingEntered(info) == .copy)
        #expect(view.performDragOperation(info))
        #expect(s.window.firstResponder === view)
        try await s.until {
            guard let banner = s.banner(s.first).map(AX.frame) else { return false }
            let pane = s.window.convertToScreen(view.convert(view.bounds, to: nil))
            return abs(banner.minY - pane.maxY) < 1 && banner.minX >= pane.minX - 1 && banner.maxX <= pane.maxX + 1
        }
        #expect(s.banner(s.second) == nil)
        let row = try await s.arrived(from: local)
        let remote = s.transfers.remotePath(row.id)
        try #require(!remote.isEmpty)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.until { s.banner(s.first) == nil && s.typed(s.first).hasSuffix(remote + " ") }
        #expect(s.typed(s.second).isEmpty)
    }

    @Test func aPastedScreenshotThatFailsShowsItsReason() async throws {
        let s = try await Panes.make()
        defer { s.close() }
        let view = try #require(s.cache.cached(s.second))
        let image = try #require(
            NSBitmapImageRep(
                bitmapDataPlanes: nil, pixelsWide: 2, pixelsHigh: 2, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
            )
        )
        let pasteboard = NSPasteboard(name: .init("rokan-test-terminal-host-\(UUID().uuidString)"))
        s.pasteboards.value.append(pasteboard)
        pasteboard.clearContents()
        pasteboard.setData(image.representation(using: .png, properties: [:]), forType: .png)
        view.pasteboard = pasteboard
        view.paste(nil)
        let dir = try #require(s.scratched.value.last)
        _ = try await s.arrived(from: dir.appending(path: "pasted-image.png").path)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .failed))
        try await s.until { s.transfers.pages(nil).first?.state == .failed }
        let reason = try #require(s.transfers.pages(nil).first).status
        #expect(!reason.isEmpty)
        try await s.until { AX.all(in: s.banner(s.second)).contains { AX.name($0) == reason || AX.value($0) == reason } }
        try await s.until { AX.find("drop-banner-\(s.second)-dismiss", in: s.window) != nil }
        AX.press(try #require(AX.find("drop-banner-\(s.second)-dismiss", in: s.window)))
        try await s.until { s.banner(s.second) == nil }
        #expect(s.cache.drops.note(for: s.second) == nil)
        #expect(s.typed(s.second).isEmpty)
    }

    private func drain() async {
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
    }

    @Test func detachAndReattachResumes() async throws {
        let s = try await present()
        defer { s.close() }
        s.feed("one")
        try await s.fixture.waitUntil { s.firstLine() == "one" }
        let container = try #require(s.view.superview)
        s.view.removeFromSuperview()
        #expect(s.view.pump.isPaused)
        s.feed("two")
        try await Task.sleep(for: .milliseconds(100))
        #expect(s.view.pump.isPaused)
        #expect(s.firstLine() == "one")
        container.addSubview(s.view)
        try await s.fixture.waitUntil { s.firstLine() == "onetwo" }
    }

    @Test func closeWhileFrameHeld() async throws {
        let s = try await present()
        defer { s.close() }
        s.feed("x")
        try await s.fixture.waitUntil { s.firstLine() == "x" }
        let handle = try #require(TerminalHandle(sessions: s.sessions, session: s.id))
        let held = handle.withFrame { frame -> UInt32 in
            s.sessions.closeSession(session: s.id)
            return frame.pointee.cells[0].ch
        }
        #expect(held == UInt32(Character("x").asciiValue!))
        try await s.fixture.waitUntil { handle.withFrame { _ in } == nil }
        try await s.fixture.waitUntil { !s.view.pump.active }
        #expect(s.view.pump.isPaused)
        #expect(s.view.releases == 1)
        #expect(s.firstLine() == "x")
    }

    @Test func queuedWakeAfterRebind() async throws {
        let s = try await present(ssh: true)
        defer { s.close() }
        let clock = Clock()
        s.view.pump.now = { clock.now }
        let generation = try #require(s.session()).generation
        let old = try #require(s.view.waker)
        #expect(s.fixture.app.mockExit(session: s.id))
        try await s.fixture.waitUntil {
            if case .exited = s.session()?.status { return true }
            return false
        }
        try s.sessions.reconnect(session: s.id)
        try await s.fixture.waitUntil { s.session()?.generation == generation + 1 && s.session()?.status == .connected }
        await drain()
        #expect(s.view.waker == nil)
        #expect(s.view.releases == 1)
        let session = try #require(s.session())
        old.fire()
        #expect(old.isPending)
        s.view.rebind(session)
        s.view.pump.tick(now: clock.now)
        clock.now += 2
        s.view.pump.tick(now: clock.now)
        #expect(s.view.pump.isPaused)
        await drain()
        #expect(s.view.pump.isPaused)
        #expect(s.view.generation == session.generation)
        try #require(s.view.waker).fire()
        await drain()
        #expect(!s.view.pump.isPaused)
    }

    private func key(_ characters: String, keyCode: UInt16, in window: NSWindow) {
        window.send(characters, keyCode: keyCode, menu: false)
    }

    @Test func linkConfirmKeys() async throws {
        let s = try await present()
        defer { s.close() }
        let window = try #require(s.view.window)
        let opened = Box<[URL]>([])
        let open = TerminalLinks.open
        TerminalLinks.open = { opened.value.append($0) }
        defer { TerminalLinks.open = open }
        TerminalLinks.handle("ssh://host", window: window) { false }
        try await s.fixture.waitUntil { window.attachedSheet != nil }
        let sheet = try #require(window.attachedSheet)
        #expect(sheet.defaultButtonCell == nil)
        key("\r", keyCode: 36, in: sheet)
        try await Task.sleep(for: .milliseconds(200))
        #expect(window.attachedSheet === sheet)
        key("\u{1b}", keyCode: 53, in: sheet)
        try await s.fixture.waitUntil { window.attachedSheet == nil }
        try await Task.sleep(for: .milliseconds(50))
        #expect(opened.value.isEmpty)
    }

    @MainActor private struct Main: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let window: NSWindow

        static func make() async throws -> Main {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let window = try #require(delegate.windowController?.window)
            window.level = .floating
            window.orderFrontRegardless()
            AX.enable(true)
            return Main(fixture: fixture, stores: stores, delegate: delegate, window: window)
        }

        var sessions: SessionsStore { stores.sessions }

        func session(_ id: String) -> SessionView? {
            sessions.snapshot.sessions.first { $0.id == id }
        }

        func show(_ ids: [String]) async throws -> [TerminalView] {
            try await fixture.waitUntil { ids.allSatisfy { session($0)?.status == .connected } }
            fixture.model.page = .terminal
            try await fixture.waitUntil { ids.allSatisfy { Panes.view($0, in: window) != nil } }
            let cache = terminals()
            return try ids.map { try #require(cache.cached($0)) }
        }

        func terminals() -> TerminalViewCache {
            delegate.windowController!.state.terminals(
                store: sessions, transfers: stores.transfers, model: fixture.model, registry: ShortcutRegistry()
            )
        }

        func feed(_ id: String, _ text: String) {
            #expect(fixture.app.mockFeed(session: id, bytes: Data(text.utf8)))
        }

        func close() {
            window.close()
            AX.enable(false)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }
    }

    @MainActor private final class FrameLog: NSObject {
        var phase = ""
        private(set) var samples: [(phase: String, frames: [String: NSRect])] = []
        private let window: NSWindow
        private let terminal: TerminalView
        private let parts: [String]
        private var link: CADisplayLink?

        init(window: NSWindow, terminal: TerminalView, parts: [String]) {
            self.window = window
            self.terminal = terminal
            self.parts = parts
            super.init()
            let link = window.contentView!.displayLink(target: self, selector: #selector(step(_:)))
            link.add(to: .main, forMode: .common)
            self.link = link
        }

        func stop() {
            link?.invalidate()
            link = nil
        }

        @objc private func step(_ link: CADisplayLink) {
            let scale = window.backingScaleFactor
            let all = AX.all(in: window)
            var frames = ["terminal": terminal.convert(terminal.bounds, to: nil)]
            for id in parts {
                frames[id] = all.first { AX.identifier($0) == id }.map { window.convertFromScreen(AX.frame($0)) } ?? .zero
            }
            let pixel = { (value: CGFloat) in (value * scale).rounded() / scale }
            samples.append((phase, frames.mapValues { NSRect(x: pixel($0.minX), y: pixel($0.minY), width: pixel($0.width), height: pixel($0.height)) }))
        }

        func moves(excluding dynamic: [String] = []) -> [String] {
            guard let first = samples.first?.frames else { return ["no frames"] }
            var moved: [String: String] = [:]
            for (index, sample) in samples.enumerated() {
                for (part, frame) in sample.frames where moved[part] == nil && !dynamic.contains(part) {
                    let start = first[part] ?? .zero
                    let deltas = [frame.minX - start.minX, frame.minY - start.minY, frame.width - start.width, frame.height - start.height]
                    if frame.isEmpty {
                        moved[part] = "\(part) missing in frame \(index) (\(sample.phase))"
                    } else if deltas.contains(where: { abs($0) > 0.5 }) {
                        moved[part] = "\(part) in frame \(index) (\(sample.phase)): \(NSStringFromRect(start)) -> \(NSStringFromRect(frame))"
                    }
                }
            }
            return moved.values.sorted()
        }
    }

    @Test(arguments: [1150, 1000] as [CGFloat]) func barsHoldStillWhileTheTerminalChanges(width: CGFloat) async throws {
        let m = try await Main.make()
        defer { m.close() }
        m.sessions.openLocal()
        let id = m.sessions.openLocal()
        let view = try #require(try await m.show([id]).first)
        m.window.setContentSize(NSSize(width: width, height: 720))
        try await m.until {
            view.frame.width > 0 && view.convert(view.bounds, to: nil).maxX <= width && AX.find("toolbar-more", in: m.window) != nil
        }
        var last = NSRect.zero
        for _ in 0..<50 where view.convert(view.bounds, to: nil) != last {
            last = view.convert(view.bounds, to: nil)
            try await m.frames(5)
        }
        let tab = try #require(m.sessions.snapshot.tabs.first { $0.leaves == [id] }).id
        let toolbar = Self.buttons
        let text = { (view.accessibilityValue() as? String) ?? "" }
        let metrics = m.fixture.model.settings.theme.metrics
        let sidebar = width >= CGFloat(metrics.sidebarWidth + metrics.centerMinWidth)
        try await m.until { (AX.find("dock-leading", in: m.window) != nil) == sidebar }
        let bars = ["tab-bar", "toolbar"] + (sidebar ? ["dock-leading"] : [])
        let dynamic = ["tab-\(tab)", "tab-close-\(tab)", "tab-new"]
        let log = FrameLog(window: m.window, terminal: view, parts: bars + toolbar + dynamic)
        defer { log.stop() }
        let frames = { (count: Int) async throws in
            let target = log.samples.count + count
            try await m.until(seconds: 5) { log.samples.count >= target }
        }
        try await frames(10)
        let scrolls = {
            AX.all(in: AX.find("tab-bar", in: m.window)).contains { "\(AX.get($0, "accessibilityRole", legacy: "AXRole") ?? "")" == "AXScrollArea" }
        }
        #expect(!scrolls())
        let initial = AX.frame(try #require(AX.find("tab-\(tab)", in: m.window)))
        let long = String(("devel@host:~/" + String(repeating: "projects/", count: 6)).prefix(60))
        for (index, title) in Array(repeating: ["clear", "devel@host:~", long], count: 3).joined().enumerated() {
            log.phase = "title \(index) \(title)"
            m.feed(id, "\u{1b}]0;\(title)\u{07}")
            try await m.until { m.session(id)?.title == title }
            try await frames(20)
        }
        let expanded = AX.frame(try #require(AX.find("tab-\(tab)", in: m.window)))
        #expect(expanded.width > initial.width)
        #expect(!scrolls())
        log.phase = "clear"
        let handle = try #require(TerminalHandle(sessions: m.fixture.app.sessions(), session: id))
        let history = { handle.withFrame { $0.pointee.history_size } ?? 0 }
        m.feed(id, (1...400).map { "line \($0)\r\n" }.joined())
        try await m.until { text().contains("line 400") }
        #expect(history() > 0)
        m.feed(id, "\u{1b}[H\u{1b}[2J\u{1b}[3J$ ")
        try await m.until { text().hasPrefix("$\n") }
        #expect(history() == 0)
        try await frames(20)
        log.phase = "output then quiet"
        try await m.until(seconds: 3) { m.session(id)?.dot == .output }
        try await m.until(seconds: 6) { m.session(id)?.dot == .quiet }
        try await frames(20)
        log.stop()
        #expect(log.moves(excluding: dynamic).isEmpty, "\(log.moves(excluding: dynamic))")
        let theme = m.fixture.model.settings.theme
        let closeOverhang = CGFloat(metrics.h24 - metrics.iconSmall) / 2
        let expectedGap = theme.spacing(2) + theme.spacing(0) - closeOverhang
        for sample in log.samples {
            let title = try #require(sample.frames[dynamic[0]])
            let close = try #require(sample.frames[dynamic[1]])
            let add = try #require(sample.frames["tab-new"])
            let bar = try #require(sample.frames["tab-bar"])
            #expect(!title.isEmpty && !close.isEmpty && !add.isEmpty)
            #expect(title.maxX <= close.minX && close.maxX <= add.minX && add.maxX <= bar.maxX)
            #expect(abs(add.minX - close.maxX - expectedGap) <= 1)
        }
        for _ in 0..<14 { m.sessions.openLocal() }
        try await m.until { scrolls() }
        let pinned = AX.frame(try #require(AX.find("tab-new", in: m.window)))
        let all = AX.frame(try #require(AX.find("all-sessions", in: m.window)))
        #expect(abs(all.minX - pinned.maxX - theme.spacing(2)) <= 1)
        m.sessions.selectTab(tab: tab)
        try await m.frames(10)
        #expect(AX.frame(try #require(AX.find("tab-new", in: m.window))) == pinned)
    }

    private static let buttons = ["toolbar-duplicate", "toolbar-split", "toolbar-sync-input", "toolbar-find", "toolbar-more"]

    @Test func anErrorNeverPushesTheToolbarButtonsOut() async throws {
        let m = try await Main.make()
        defer { m.close() }
        let id = m.sessions.openLocal()
        _ = try await m.show([id])
        m.window.setContentSize(NSSize(width: 1400, height: 720))
        #expect(m.sessions.duplicate(session: "missing") == nil)
        let frame = { (id: String) in AX.find(id, in: m.window).map { m.window.convertFromScreen(AX.frame($0)) } }
        try await m.until { frame("toolbar-error") != nil && Self.buttons.allSatisfy { frame($0) != nil } }
        let inset = m.fixture.model.settings.theme.spacing(0)
        m.window.setContentSize(NSSize(width: 1000, height: 720))
        let shown = Self.buttons
        let inside = { (id: String, bar: NSRect) in
            frame(id).map { $0.minX >= bar.minX + inset - 0.5 && $0.maxX <= bar.maxX - inset + 0.5 } == true
        }
        try? await m.until { frame("toolbar-error") != nil && frame("toolbar").map { bar in shown.allSatisfy { inside($0, bar) } } == true }
        let bar = try #require(frame("toolbar"))
        for id in shown {
            #expect(inside(id, bar), "\(id) at \(String(describing: frame(id))) outside \(bar)")
        }
    }

    @Test(arguments: ["L | R, close R", "A | (B | C), close A", "(A | B) | C, close C"])
    func closingAPaneKeepsTheOthersDrawing(shape: String) async throws {
        let m = try await Main.make()
        defer { m.close() }
        let a = m.sessions.openLocal()
        let ids: [String]
        let closed: String
        switch shape {
        case "A | (B | C), close A":
            let b = try #require(m.sessions.split(session: a, axis: .horizontal))
            ids = [a, b, try #require(m.sessions.split(session: b, axis: .horizontal))]
            closed = a
        case "(A | B) | C, close C":
            let c = try #require(m.sessions.split(session: a, axis: .horizontal))
            ids = [a, try #require(m.sessions.split(session: a, axis: .horizontal)), c]
            closed = c
        default:
            ids = [a, try #require(m.sessions.split(session: a, axis: .horizontal))]
            closed = ids[1]
        }
        try await m.until { m.sessions.activeTab?.leaves == ids }
        let all = try await m.show(ids)
        let text = { (view: TerminalView) in (view.accessibilityValue() as? String) ?? "" }
        for id in ids { m.feed(id, "pane \(id.suffix(4))") }
        try await m.until { zip(ids, all).allSatisfy { text($1).hasPrefix("pane \($0.suffix(4))") } }
        let survivors = ids.filter { $0 != closed }
        let views = survivors.map { id in all[ids.firstIndex(of: id)!] }
        try await m.until(seconds: 4) { views.allSatisfy(\.pump.isPaused) }
        let before = views.map { ($0.frame.width, $0.grid.cols) }
        m.sessions.closeSession(session: closed)
        try await m.until { m.sessions.activeTab?.leaves == survivors }
        try? await m.fixture.waitUntil { zip(views, before).allSatisfy { $0.window === m.window && $0.frame.width > $1.0 } }
        for (id, (view, (width, cols))) in zip(survivors, zip(views, before)) {
            let pane = "pane \(id.suffix(4))"
            #expect(view.superview is TerminalSlot && view.window === m.window && Panes.view(id, in: m.window) === view, "\(pane) slot")
            #expect(m.terminals().cached(id) === view && view.closes == 0, "\(pane) cache")
            #expect(view.frame.width > width && view.grid.cols > cols, "\(pane) grid")
            #expect(view.pump.visible, "\(pane) visibility")
            #expect(view.rowLayers.first?.contents != nil && text(view).hasPrefix(pane), "\(pane) row bitmaps")
        }
        let generations = views.map(\.drawnGeneration)
        let fresh = survivors.map { _ in "fresh-\(UUID().uuidString.prefix(8))" }
        for (id, line) in zip(survivors, fresh) { m.feed(id, " " + line) }
        try await m.until { zip(views, zip(generations, fresh)).allSatisfy { $0.drawnGeneration > $1.0 && text($0).contains($1.1) } }
    }

    @Test func tabContextMenuKeepsTheActivePane() async throws {
        let m = try await Main.make()
        defer { m.close() }
        let background = m.sessions.openLocal()
        let foreground = m.sessions.openLocal()
        _ = try await m.show([foreground])
        let tab = try #require(m.sessions.snapshot.tabs.first { $0.leaves == [background] })
        let rect = m.window.convertFromScreen(AX.frame(try await m.element("tab-\(tab.id)")))
        Probe.rightClick(at: NSPoint(x: rect.midX, y: rect.midY), in: m.window)
        _ = try await m.element("ui-close-other-tabs")
        try await m.frames(2)
        #expect(m.sessions.activeTab?.focused == foreground)
    }

    @Test func theTabSpeaksTheNotice() async throws {
        _ = Keeper.window
        let fixture = try await Fixture.make(Fixture.showcase)
        let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
        let window = try #require(delegate.windowController?.window)
        AX.enable(true)
        defer {
            window.close()
            AX.enable(false)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }
        let sessions = stores.sessions
        let background = sessions.openLocal()
        let foreground = sessions.openLocal()
        try await fixture.waitUntil { sessions.snapshot.sessions.filter { $0.status == .connected }.count == 2 }
        fixture.model.page = .terminal
        let tab = try #require(sessions.snapshot.tabs.first { $0.leaves == [background] }).id
        #expect(sessions.activeTab?.focused == foreground)
        let value = { AX.find("tab-\(tab)", in: window).map(AX.value) }
        try await fixture.waitUntil { value() == "" }
        #expect(fixture.app.mockFeed(session: background, bytes: Data("\u{1b}]9;done\u{07}".utf8)))
        try await fixture.waitUntil { sessions.snapshot.sessions.first { $0.id == background }?.notice?.body == "done" }
        try await fixture.waitUntil { value() == "done" }
        sessions.selectTab(tab: tab)
        try await fixture.waitUntil { value() == "" }
    }

    @Test func theCommandBarButtonsShowHistoryAndToggleSyncInput() async throws {
        let m = try await Main.make()
        defer { m.close() }
        let id = m.sessions.openLocal()
        _ = try await m.show([id])
        let state = m.delegate.windowController!.state
        if !m.fixture.model.settings.snapshot.commandBar { await state.setCommandBar(true, settings: m.fixture.model.settings).value }
        try await m.until { AX.find("command-history-button", in: m.window) != nil && AX.find("command-sync-input", in: m.window) != nil }
        AX.press(try #require(AX.find("command-sync-input", in: m.window)))
        try await m.until { AX.find("sync-\(id)", in: m.window.attachedSheet) != nil }
        let sheet = try #require(m.window.attachedSheet)
        #expect(!m.sessions.snapshot.syncInput)
        let start = try #require(AX.find("sync-start", in: sheet))
        #expect(!AX.enabled(start))
        AX.press(try #require(AX.find("sync-\(id)", in: sheet)))
        try await m.until { AX.find("sync-start", in: sheet).map(AX.enabled) == true }
        AX.press(try #require(AX.find("sync-start", in: sheet)))
        try await m.until { m.sessions.snapshot.syncInput && m.window.attachedSheet == nil }
        #expect(m.session(id)?.receiving == true)
        AX.press(try #require(AX.find("command-sync-input", in: m.window)))
        try await m.until { !m.sessions.snapshot.syncInput && AX.find("command-history-button", in: m.window) != nil }
        AX.press(try #require(AX.find("command-history-button", in: m.window)))
        try await m.until { m.fixture.model.settings.layout(page: "terminal")?.bottom.active == "command-history" }
    }
}
