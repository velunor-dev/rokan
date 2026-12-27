import AppKit
import Carbon.HIToolbox
import RokanCore
@testable import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct SyncInputTests {
    private func scene(targets: Int) async throws -> (TerminalViewTests.Scene, [String]) {
        let s = try await TerminalViewTests.scene(ssh: true)
        let connection = try await s.fixture.firstConnectionID
        let ids = (0..<targets).map { _ in s.sessions.connect(connection: connection) }
        try await s.fixture.waitUntil {
            ids.allSatisfy { id in s.sessions.state().sessions.first { $0.id == id }?.status == .connected }
        }
        for id in [s.id] + ids { _ = out(s, id) }
        return (s, ids)
    }

    private func sync(_ s: TerminalViewTests.Scene, _ targets: [String]) {
        let ids = Set(targets + [s.id])
        let sessions = s.sessions.state().sessions.filter { ids.contains($0.id) }
        #expect(s.sessions.setSyncTargets(targets: Dictionary(uniqueKeysWithValues: sessions.map { ($0.id, $0.syncTarget) })))
    }

    private func out(_ s: TerminalViewTests.Scene, _ id: String) -> String {
        String(decoding: s.fixture.app.mockOutbound(session: id), as: UTF8.self)
    }

    private func feed(_ s: TerminalViewTests.Scene, _ id: String, _ text: String) {
        #expect(s.fixture.app.mockFeed(session: id, bytes: Data(text.utf8)))
    }

    @Test func keysReachOnlyReceivingSessions() async throws {
        let (s, targets) = try await scene(targets: 2)
        defer { s.close() }
        let (b, c) = (targets[0], targets[1])
        sync(s, targets)
        s.sessions.setReceiving(session: c, target: try #require(s.sessions.state().sessions.first { $0.id == c }).syncTarget, on: false)
        #expect(s.press("x", code: kVK_ANSI_X) == "x")
        #expect(out(s, b) == "x")
        s.sessions.setReceiving(session: c, target: try #require(s.sessions.state().sessions.first { $0.id == c }).syncTarget, on: true)
        #expect(s.press("y", code: kVK_ANSI_Y) == "y")
        #expect(out(s, c) == "y")
        #expect(out(s, b) == "y")
        _ = s.sessions.setSyncTargets(targets: [:])
        #expect(s.press("z", code: kVK_ANSI_Z) == "z")
        sync(s, targets)
        #expect(s.press("w", code: kVK_ANSI_W) == "w")
        #expect(out(s, b) == "w")
    }

    @Test func syncedInputCountsAtThePeer() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = try #require(s.sessions.state().sessions.first { $0.id == targets[0] })
        let peer = TerminalView(sessions: s.sessions, session: b, settings: s.settings, registry: ShortcutRegistry())
        defer { peer.close() }
        let start = peer.typed
        sync(s, targets)
        #expect(s.press("x", code: kVK_ANSI_X) == "x")
        #expect(out(s, b.id) == "x")
        #expect(peer.typed == start + 1)
    }

    @Test func typingInAnExcludedPaneStaysLocal() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        sync(s, targets)
        s.sessions.setReceiving(session: s.id, target: try #require(s.sessions.state().sessions.first { $0.id == s.id }).syncTarget, on: false)
        #expect(s.press("x", code: kVK_ANSI_X) == "x")
        s.sessions.setReceiving(session: s.id, target: try #require(s.sessions.state().sessions.first { $0.id == s.id }).syncTarget, on: true)
        #expect(s.press("y", code: kVK_ANSI_Y) == "y")
        #expect(out(s, b) == "y")
    }

    @Test func eachTargetEncodesInItsOwnMode() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        feed(s, b, "\u{1b}[?1h")
        sync(s, targets)
        let up = String(UnicodeScalar(UInt16(NSUpArrowFunctionKey))!)
        #expect(s.press(up, [.numericPad, .function], code: kVK_UpArrow) == "\u{1b}[A")
        #expect(out(s, b) == "\u{1b}OA")
    }

    @Test func aKittyTargetGetsItsOwnPressAndRelease() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        feed(s, b, "\u{1b}[>11u")
        sync(s, targets)
        s.view.keyDown(with: s.keyEvent(.keyDown, "a", code: kVK_ANSI_A))
        s.view.keyUp(with: s.keyEvent(.keyUp, "a", code: kVK_ANSI_A))
        #expect(s.outbound() == "a")
        #expect(out(s, b) == "\u{1b}[97u\u{1b}[97;1:3u")
    }

    @Test func pasteAndCommittedTextAreShared() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        feed(s, b, "\u{1b}[?2004h")
        sync(s, targets)
        let pasteboard = NSPasteboard(name: .init("rokan-sync-test"))
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        pasteboard.setString("ls\u{1b}x\n", forType: .string)
        s.view.pasteboard = pasteboard
        s.view.paste(nil)
        #expect(s.outbound() == "ls\u{1b}x\r")
        #expect(out(s, b) == "\u{1b}[200~lsx\n\u{1b}[201~")
        s.view.insertText("你好", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(s.outbound() == "你好")
        #expect(out(s, b) == "\u{1b}[200~你好\u{1b}[201~")
    }

    @Test func insertedTextIsNotShared() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        sync(s, targets)
        #expect(s.view.insert("/tmp/x.png "))
        #expect(s.outbound() == "/tmp/x.png ")
        #expect(out(s, b).isEmpty)
        s.feed("\u{1b}[?2004h")
        feed(s, b, "\u{1b}[?2004h")
        #expect(s.view.insert("/tmp/x.png "))
        #expect(s.outbound() == "\u{1b}[200~/tmp/x.png \u{1b}[201~")
        #expect(out(s, b).isEmpty)
        #expect(s.press("z", code: kVK_ANSI_Z) == "z")
        #expect(out(s, b) == "z")
    }

    @Test func mouseAndWheelAreNotShared() async throws {
        let (s, targets) = try await scene(targets: 1)
        defer { s.close() }
        let b = targets[0]
        s.feed("\u{1b}[?1000h")
        feed(s, b, "\u{1b}[?1000h")
        sync(s, targets)
        s.click(col: 2.5, row: 1.5)
        #expect(s.outbound() == "\u{1b}[M\u{20}\u{23}\u{22}\u{1b}[M\u{23}\u{23}\u{22}")
        s.view.scrollWheel(with: NSEvent(cgEvent: CGEvent(scrollWheelEvent2Source: CGEventSource(stateID: .privateState), units: .line, wheelCount: 1, wheel1: 1, wheel2: 0, wheel3: 0)!)!)
        let wheel = s.fixture.app.mockOutbound(session: s.id)
        #expect(wheel.count == 6)
        #expect(Array(wheel.prefix(4)) == Array("\u{1b}[M\u{60}".utf8))
        #expect(s.press("z", code: kVK_ANSI_Z) == "z")
        #expect(out(s, b) == "z")
    }

    @Test func authFailureMethodLabels() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(.firstRun, locale: "en")
            defer { fixture.model.shutdown() }
            let methods = ["publickey", "password", "custom"]
            #expect(LoginFailureSheet.methods(methods) == "SSH Key, Password, custom")
            try await fixture.speaking("zh-Hans") {
                #expect(LoginFailureSheet.methods(methods) == "SSH 密钥、密码、custom")
            }
        }
    }

    @Test func bannerContent() {
        let me = SessionView.sample("me", receiving: true)
        let sessions = [me, SessionView.sample("b", receiving: true), SessionView.sample("c", receiving: true), SessionView.sample("d", receiving: false)]
        let snapshot = { (sync: Bool, sessions: [SessionView]) in
            SessionsSnapshot(tabs: [], active: nil, focused: nil, ending: nil, sessions: sessions, syncInput: sync)
        }
        #expect(SyncBanner.content(for: me, snapshot: snapshot(false, sessions)) == nil)
        let receiving = SyncBanner.Content(text: labelCount(id: "ui-sync-receiving", n: 2), action: L("ui-sync-exclude"), receiving: true)
        #expect(SyncBanner.content(for: me, snapshot: snapshot(true, sessions)) == receiving)
        let out = SessionView.sample("d", receiving: false)
        let excluded = SyncBanner.Content(text: L("ui-sync-not-receiving"), action: L("ui-sync-include"), receiving: false)
        #expect(SyncBanner.content(for: out, snapshot: snapshot(true, sessions)) == excluded)
        let gone = SessionView.sample("e", .local, .disconnected(reason: "x"))
        #expect(SyncBanner.content(for: gone, snapshot: snapshot(true, sessions + [gone])) == nil)
    }

    @Test func duplicateTargetsIdentifyTheirPaneAndContainer() async throws {
        let (fixture, stores) = try await Fixture.watchingContainers()
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let store = stores.sessions
        let first = store.connect(connection: Fixture.Showcase.hosts[0])
        let container = try #require(stores.containers.selected)
        let job = try #require(stores.containers.enter(container.id))
        try #require(await stores.containers.finishEntry(job, sessions: store))
        let second = try #require(store.focusedSession)
        try await fixture.waitUntil { store.snapshot.sessions.allSatisfy { $0.status == .connected } }
        host.present(NSHostingView(rootView: SyncInputSheet().environment(store).environment(fixture.model.settings)))
        let a = try #require(host.element("sync-\(first)"))
        let b = try #require(host.element("sync-\(second.id)"))
        #expect(AX.name(a).contains("Tab 1, pane 1"))
        #expect(AX.name(b).contains("Tab 2, pane 1"))
        #expect(AX.name(b).contains(container.name))
    }

    @Test func bannerWrapsInANarrowPane() async throws {
        let s = try await TerminalPageTests.Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connectFirst().id
        _ = s.store.setSyncTargets([id: try #require(s.session(id)).syncTarget])
        let session = try #require(s.session(id))
        #expect(SyncBanner.content(for: session, snapshot: s.store.snapshot) != nil)
        let size = { (width: CGFloat) in
            NSHostingController(rootView: SyncBanner(session: session, store: s.store).environment(s.fixture.model.settings))
                .sizeThatFits(in: CGSize(width: width, height: 10_000))
        }
        let wide = size(10_000)
        let pane = 160 * CGFloat(s.fixture.model.settings.theme.metrics.scale)
        let narrow = size(pane)
        #expect(narrow.width <= pane)
        #expect(narrow.height > wide.height)
    }

    @Test func toolbarSwitchShowsItsState() async throws {
        let s = try await TerminalPageTests.Scene.make()
        defer { s.fixture.model.shutdown() }
        let session = try await s.connectFirst()
        let registry = ShortcutRegistry()
        let settings = s.fixture.model.settings
        let window = WindowState()
        TerminalToolbar.run(.syncInput, store: s.store, session: session, registry: registry, settings: settings, window: window, confirmer: AnsweringConfirmer(true))
        #expect(window.sheet == .syncInput)
        #expect(!s.store.snapshot.syncInput)
        #expect(s.store.setSyncTargets(SyncInputSheet.initial(s.store.snapshot)))
        #expect(s.store.snapshot.syncInput)
        #expect(TerminalToolbar.selected(.syncInput, snapshot: s.store.snapshot, settings: settings.snapshot))
        TerminalToolbar.run(.syncInput, store: s.store, session: session, registry: registry, settings: settings, window: WindowState(), confirmer: AnsweringConfirmer(true))
        #expect(!s.store.snapshot.syncInput)
        #expect(!TerminalToolbar.selected(.syncInput, snapshot: s.store.snapshot, settings: settings.snapshot))
        #expect(!TerminalToolbar.more(for: session).contains(.syncInput))
    }
}
