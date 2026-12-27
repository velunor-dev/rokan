// Terminal page tests cover pane layout, cached views, input routing and reconnect feedback.
// Compare rendered banner regions with allowance for subpixel shifts between isolated and in-page text.
// pixel takes y in points: half a point is one pixel on a Retina display.
import AppKit
import RokanCore
import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct TerminalPageTests {
    @MainActor struct Scene {
        let fixture: Fixture
        let store: SessionsStore

        static func make() async throws -> Scene {
            let fixture = try await Fixture.make(Fixture.populated)
            return Scene(fixture: fixture, store: SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge))
        }

        func session(_ id: String) -> SessionView? {
            store.snapshot.sessions.first { $0.id == id }
        }

        func connected(_ id: String) async throws -> SessionView {
            try await fixture.waitUntil { session(id)?.status == .connected }
            return try #require(session(id))
        }

        func connectFirst() async throws -> SessionView {
            try await connected(store.connect(connection: try await fixture.firstConnectionID))
        }

        func cache() -> TerminalViewCache {
            TerminalViewCache(
                store: store, transfers: TransfersStore(transfers: fixture.app.transfers(), bridge: fixture.bridge), model: fixture.model,
                registry: ShortcutRegistry(), reduceMotion: { false }
            )
        }
    }

    @Test func storeRefetchesOnChange() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let sessions = s.fixture.app.sessions()
        let id = sessions.openLocal()
        try await s.fixture.waitUntil { s.store.snapshot.tabs.count == 1 && s.store.snapshot.sessions.map(\.id) == [id] }
        _ = try sessions.split(session: id, axis: .horizontal, before: false)
        try await s.fixture.waitUntil {
            if case .split = s.store.activeTab?.layout { return true }
            return false
        }
    }

    @Test(arguments: [true, false]) func viewCacheReleasesClosedSessions(pruneFirst: Bool) async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let cache = s.cache()
        let kept = try await s.connected(s.store.openLocal())
        let closed = try await s.connected(s.store.openLocal())
        let keptView = cache.view(for: kept)
        let closedView = cache.view(for: closed)
        let slot = TerminalSlot()
        slot.show(closedView, focused: false)
        s.store.closeSession(session: closed.id)
        #expect(s.session(closed.id) == nil)
        if pruneFirst {
            cache.prune(keeping: s.store.snapshot.sessions)
            #expect(closedView.closes == 1)
            TerminalHost.dismantleNSView(slot, coordinator: ())
        } else {
            TerminalHost.dismantleNSView(slot, coordinator: ())
            #expect(closedView.closes == 0)
            cache.prune(keeping: s.store.snapshot.sessions)
        }
        #expect(closedView.superview == nil)
        #expect(cache.count == 1)
        #expect(cache.view(for: kept) === keptView)
        try await Task.sleep(for: .milliseconds(50))
        #expect(closedView.closes == 1)
        #expect(closedView.releases == 1)
        #expect(keptView.closes == 0)
    }

    @Test func theCacheGivesNewViewsTheInjectedReduceMotion() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let asked = Box(0)
        let cache = TerminalViewCache(
            store: s.store, transfers: TransfersStore(transfers: s.fixture.app.transfers(), bridge: s.fixture.bridge),
            model: s.fixture.model, registry: ShortcutRegistry(), reduceMotion: { asked.value += 1; return true }
        )
        let view = cache.view(for: try await s.connected(s.store.openLocal()))
        #expect(view.reduceMotion())
        #expect(asked.value == 1)
    }

    @Test func aLongReconnectFailureKeepsTheBannerOneRowHigh() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        AX.enable(true)
        defer { AX.enable(false) }
        let id = try await s.connectFirst().id
        #expect(s.fixture.app.mockExit(session: id))
        try await s.fixture.waitUntil { s.session(id)?.canReconnect == true }
        let session = try #require(s.session(id))
        let settings = s.fixture.model.settings
        let hosting = NSHostingView(rootView: StatusBanner(session: session, store: s.store).environment(settings).environment(WindowState()))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 120), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = hosting
        let row = CGFloat(settings.theme.metrics.h32).rounded(.up)
        #expect(hosting.fittingSize.height == row)
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        s.fixture.lockUnseen()
        let reason = try #require(s.store.reconnect(session: id))
        AX.press(try #require(AX.find("banner-reconnect-\(id)", in: window)))
        let named = { (element: NSObject) in AX.name(element) == reason || AX.value(element) == reason }
        try await s.fixture.waitUntil {
            hosting.layoutSubtreeIfNeeded()
            return AX.all(in: window).contains(where: named)
        }
        #expect(hosting.fittingSize.height == row)
        let text = try #require(AX.all(in: window).first(where: named))
        let banner = window.convertToScreen(hosting.convert(hosting.bounds, to: nil))
        let shown = AX.frame(text)
        #expect(shown.minY >= banner.maxY - row - 0.5 && shown.maxY <= banner.maxY + 0.5, "\(shown) outside the row of \(banner)")
        #expect(shown.maxX <= banner.maxX + 0.5)
        #expect(shown.width < NSAttributedString(string: reason, attributes: [.font: settings.theme.font(.body)]).size().width)
        #expect(AX.get(text, "accessibilityHelp", legacy: "AXHelp") as? String == reason)
    }

    @Test func cacheRebindsOnReconnect() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let cache = s.cache()
        let session = try await s.connectFirst()
        let view = cache.view(for: session)
        #expect(s.fixture.app.mockExit(session: session.id))
        try await s.fixture.waitUntil {
            if case .exited = s.session(session.id)?.status { return true }
            return false
        }
        s.store.reconnect(session: session.id)
        #expect(s.store.error == nil)
        try await s.fixture.waitUntil { s.session(session.id)?.generation == session.generation + 1 }
        let reopened = try await s.connected(session.id)
        #expect(cache.view(for: reopened) === view)
        #expect(view.generation == reopened.generation)
    }

    @Test func ratioPath() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let a = s.store.openLocal()
        let b = try #require(s.store.split(session: a, axis: .horizontal))
        _ = try #require(s.store.split(session: b, axis: .vertical))
        let state = WindowState()
        state.terminalReduceMotion = { false }
        let page = TerminalPage(store: s.store, registry: ShortcutRegistry())
            .environment(s.fixture.model.settings)
            .environment(s.fixture.model)
            .environment(state)
            .environment(TransfersStore(transfers: s.fixture.app.transfers(), bridge: s.fixture.bridge))
            .environment(MonitorStore(monitor: s.fixture.app.monitor(), bridge: s.fixture.bridge))
            .environment(PromptsStore(prompts: s.fixture.app.prompts(), bridge: s.fixture.bridge))
            .environment(CommandsStore(commands: s.fixture.app.commands(), bridge: s.fixture.bridge))
        let hosting = NSHostingView(rootView: page)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        let splitters = Self.descendants(of: hosting).compactMap { $0 as? SplitterView }
        #expect(splitters.count == 2)
        let nested = try #require(splitters.first { $0.axis == .vertical })
        #expect(Set(splitters.map { $0.accessibilityIdentifier() }) == ["split", "split-1"])
        #expect(nested.accessibilityIdentifier() == "split-1")
        let start = nested.convert(NSPoint(x: nested.bounds.midX, y: nested.bounds.midY), to: nil)
        let mouse = { (type: NSEvent.EventType, dy: CGFloat) in
            NSEvent.mouseEvent(
                with: type, location: NSPoint(x: start.x, y: start.y - dy), modifierFlags: [], timestamp: 0,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )!
        }
        nested.mouseEntered(with: NSEvent())
        #expect(nested.line.map { $0.width == nested.bounds.width && $0.height < nested.bounds.height } == true)
        nested.mouseDown(with: mouse(.leftMouseDown, 0))
        nested.mouseDragged(with: mouse(.leftMouseDragged, 40))
        nested.mouseUp(with: mouse(.leftMouseUp, 40))
        guard case .split(_, let rootRatio, _, .split(_, let nestedRatio, _, _)) = s.store.activeTab?.layout else {
            Issue.record("layout is not a | (b / c)")
            return
        }
        #expect(rootRatio == 0.5)
        #expect(nestedRatio > 0.5)
    }

    @Test func expandingAndRestoringKeepsEachTerminalInTheWindow() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let a = s.store.openLocal()
        let b = try #require(s.store.split(session: a, axis: .horizontal))
        s.store.focus(session: a)
        let state = WindowState()
        state.terminalReduceMotion = { false }
        let page = TerminalPage(store: s.store, registry: ShortcutRegistry())
            .environment(s.fixture.model.settings)
            .environment(s.fixture.model)
            .environment(state)
            .environment(TransfersStore(transfers: s.fixture.app.transfers(), bridge: s.fixture.bridge))
            .environment(MonitorStore(monitor: s.fixture.app.monitor(), bridge: s.fixture.bridge))
            .environment(PromptsStore(prompts: s.fixture.app.prompts(), bridge: s.fixture.bridge))
            .environment(CommandsStore(commands: s.fixture.app.commands(), bridge: s.fixture.bridge))
        let hosting = NSHostingView(rootView: page)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = hosting
        let shown = { (ids: Set<String>) in
            try await s.fixture.waitUntil {
                hosting.layoutSubtreeIfNeeded()
                let views = Self.descendants(of: hosting).compactMap { $0 as? TerminalView }
                return Set(views.map(\.sessionID)) == ids && views.allSatisfy { $0.window === window }
            }
        }
        try await shown([a, b])
        for expected in [Set([a]), [a, b], [a], [a, b]] {
            state.toggleExpanded(a, in: try #require(s.store.activeTab), store: s.store)
            try await shown(expected)
            for _ in 0..<3 {
                try await Task.sleep(for: .milliseconds(20))
                hosting.layoutSubtreeIfNeeded()
            }
            try await shown(expected)
        }
    }

    @Test func anExpandedTabStaysExpandedAcrossFocusChangesUntilRestored() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let a = s.store.openLocal()
        let b = try #require(s.store.split(session: a, axis: .horizontal))
        s.store.focus(session: a)
        let tab = try #require(s.store.activeTab).id
        let state = WindowState()
        let (hosting, window) = Self.host(s, state: state)
        defer { window.close() }
        let shown = { (ids: Set<String>) in
            try await s.fixture.waitUntil {
                hosting.layoutSubtreeIfNeeded()
                return Set(Self.descendants(of: hosting).compactMap { ($0 as? TerminalView)?.sessionID }) == ids
            }
        }
        try await shown([a, b])
        state.toggleExpanded(a, in: try #require(s.store.activeTab), store: s.store)
        try await shown([a])
        s.store.focus(session: b)
        try await shown([b])
        let other = s.store.openLocal()
        try await shown([other])
        s.store.selectTab(tab: tab)
        try await shown([b])
        state.toggleExpanded(b, in: try #require(s.store.activeTab), store: s.store)
        try await shown([a, b])
    }

    @Test func closingTheExpandedPaneOrItsTabClearsOnlyThatTabsExpandedState() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let a = s.store.openLocal()
        try #require(s.store.split(session: a, axis: .horizontal) != nil)
        let first = try #require(s.store.activeTab).id
        let c = s.store.openLocal()
        try #require(s.store.split(session: c, axis: .horizontal) != nil)
        let second = try #require(s.store.activeTab).id
        let third = s.store.openLocal()
        try #require(s.store.split(session: third, axis: .horizontal) != nil)
        let kept = try #require(s.store.activeTab).id
        let state = WindowState()
        let (hosting, window) = Self.host(s, state: state)
        defer { window.close() }
        for tab in [kept, second, first] {
            s.store.selectTab(tab: tab)
            let shown = try #require(s.store.activeTab)
            state.toggleExpanded(shown.focused, in: shown, store: s.store)
        }
        #expect(state.expanded == [first, second, kept])
        let expanded = { (ids: Set<String>) in
            try await s.fixture.waitUntil {
                hosting.layoutSubtreeIfNeeded()
                return state.expanded == ids
            }
        }
        s.store.closeSession(session: try #require(s.store.activeTab).focused)
        try await expanded([second, kept])
        let alone = try #require(s.store.activeTab)
        #expect(alone.id == first && alone.leaves.count == 1)
        let expand = try #require(SplitItem.choices(expanded: state.expanded.contains(alone.id), alone: true, settings: s.fixture.model.settings).first { $0.value == "split-menu-expand" })
        #expect(expand.title == L("ui-expand-pane") && !expand.enabled)
        s.store.closeTab(tab: second)
        try await expanded([kept])
    }

    static func host(_ s: Scene, state: WindowState) -> (NSHostingView<some View>, NSWindow) {
        state.terminalReduceMotion = { false }
        let page = TerminalPage(store: s.store, registry: ShortcutRegistry())
            .environment(s.fixture.model.settings)
            .environment(s.fixture.model)
            .environment(state)
            .environment(TransfersStore(transfers: s.fixture.app.transfers(), bridge: s.fixture.bridge))
            .environment(MonitorStore(monitor: s.fixture.app.monitor(), bridge: s.fixture.bridge))
            .environment(PromptsStore(prompts: s.fixture.app.prompts(), bridge: s.fixture.bridge))
            .environment(CommandsStore(commands: s.fixture.app.commands(), bridge: s.fixture.bridge))
        let hosting = NSHostingView(rootView: page)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        return (hosting, window)
    }

    @Test func duplicateSsh() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let session = try await s.connectFirst()
        let copy = try #require(s.store.duplicate(session: session.id))
        #expect(s.store.snapshot.tabs.count == 2)
        #expect(s.store.snapshot.tabs.contains { $0.layout == .leaf(session: copy) })
        #expect(s.session(copy)?.target == session.target)
        guard case .ssh(let connection, _) = s.session(copy)?.target else {
            Issue.record("duplicate is not an SSH session")
            return
        }
        #expect(connection == (try await s.fixture.firstConnectionID))
    }

    @Test func interruptedSinglePane() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let session = try await s.connectFirst()
        #expect(s.fixture.app.mockDisconnect(session: session.id))
        try await s.fixture.waitUntil { s.session(session.id)?.interrupted == true }
        let tab = try #require(s.store.activeTab)
        #expect(TerminalToolbar.marksInterrupted(tab: tab, session: try #require(s.session(session.id))))
        s.store.reconnect(session: session.id)
        #expect(s.store.error == nil)
        #expect(s.fixture.app.mockReconnected(session: session.id))
        let restored = try await s.connected(session.id)
        #expect(!restored.interrupted)
        #expect(!TerminalToolbar.marksInterrupted(tab: tab, session: restored))
    }

    @Test func aTabThatDoesNotFitKeepsItsPadding() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connected(s.store.openLocal()).id
        #expect(s.fixture.app.mockFeed(session: id, bytes: Data("\u{1b}]0;WWWWWWWWWW WWWWWWWWWW WWWWWWWWWW\u{07}".utf8)))
        try await s.fixture.waitUntil { s.store.activeTab?.title.contains("WWWW") == true }
        let (hosting, window) = Self.host(s, state: WindowState())
        AX.enable(true)
        defer { AX.enable(false); window.close() }
        let tab = try #require(s.store.activeTab).id
        try await s.fixture.waitUntil(laying: hosting) { AX.find("tab-\(tab)", in: window) != nil }
        let bar = try #require(AX.frame("tab-bar", in: window))
        let label = try #require(AX.frame("tab-\(tab)", in: window))
        #expect(abs(label.minX - bar.minX - 2 * s.fixture.model.settings.theme.spacing(2)) < 1)
    }

    @Test func aBackgroundPaneNoticeLeadsItsTab() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let first = try await s.connected(s.store.openLocal())
        let second = try #require(s.store.split(session: first.id, axis: .horizontal))
        _ = try await s.connected(second)
        s.store.focus(session: first.id)
        try await s.fixture.waitUntil { s.store.activeTab?.focused == first.id }
        #expect(s.fixture.app.mockFeed(session: second, bytes: Data("\u{1b}]9;done\u{07}".utf8)))
        try await s.fixture.waitUntil { s.session(second)?.notice?.body == "done" }
        #expect(s.store.activeTab?.statusText == "done")
        #expect(TabBar.allSessions(s.store.snapshot).first { $0.value == second }?.icon == .bell)
    }

    @Test func liveSplitterClamped() async throws {
        let p = try await SearchTests.Page.make()
        defer { p.fixture.model.shutdown() }
        let a = try await p.open(fed: "")
        let b = try #require(p.store.split(session: a, axis: .horizontal))
        p.update()
        let views = try [p.view(a), p.view(b)]
        views.forEach { $0.pump.tick(now: 1) }
        let sent = views.map(\.lastResize)
        let splitter = try #require(Self.descendants(of: p.hosting).compactMap { $0 as? SplitterView }.first)
        let start = splitter.convert(NSPoint(x: splitter.bounds.midX, y: splitter.bounds.midY), to: nil)
        let mouse = { (type: NSEvent.EventType, dx: CGFloat) in
            NSEvent.mouseEvent(
                with: type, location: NSPoint(x: start.x + dx, y: start.y), modifierFlags: [], timestamp: 0,
                windowNumber: p.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )!
        }
        splitter.mouseDown(with: mouse(.leftMouseDown, 0))
        for dx in stride(from: -100.0, through: -2000.0, by: -380.0) {
            splitter.mouseDragged(with: mouse(.leftMouseDragged, dx))
            await Self.drain()
            p.update()
        }
        #expect(splitter.ratio == 0.1)
        #expect(views[0].frame.width >= p.hosting.bounds.width * 0.1 - 1)
        #expect(views.map(\.lastResize) == sent)
        #expect(views[0].grid != (sent[0]?.cols ?? 0, sent[0]?.rows ?? 0))
        views.forEach { $0.pump.tick(now: 2) }
        #expect(views.map { $0.lastResize.map { ($0.cols, $0.rows) } ?? (0, 0) }.elementsEqual(views.map(\.grid)) { $0 == $1 })
        splitter.mouseUp(with: mouse(.leftMouseUp, -2000))
        guard case .split(_, let ratio, _, _) = p.store.activeTab?.layout else {
            Issue.record("layout is not a | b")
            return
        }
        #expect(ratio == 0.1)
    }

    @Test func arrowKeysMoveAFocusedSplitter() async throws {
        let p = try await SearchTests.Page.make()
        defer { p.fixture.model.shutdown() }
        let a = try await p.open(fed: "")
        _ = try #require(p.store.split(session: a, axis: .horizontal))
        p.update()
        let tab = try #require(p.store.activeTab?.id)
        let ratio = { () -> Float? in
            guard case .split(_, let ratio, _, _) = p.fixture.app.sessions().state().tabs.first(where: { $0.id == tab })?.layout
            else { return nil }
            return ratio
        }
        let splitter = try #require(Self.descendants(of: p.hosting).compactMap { $0 as? SplitterView }.first)
        #expect(p.window.makeFirstResponder(splitter))
        let right = String(UnicodeScalar(NSRightArrowFunctionKey)!)
        let arrow = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.numericPad, .function], timestamp: 0,
            windowNumber: p.window.windowNumber, context: nil, characters: right, charactersIgnoringModifiers: right,
            isARepeat: false, keyCode: 124
        ))
        p.window.firstResponder?.keyDown(with: arrow)
        #expect(ratio() == 0.5 + SplitterView.step)
        p.store.setRatio(tab: tab, path: [], ratio: 0.9)
        try await p.fixture.waitUntil { p.store.activeTab.map { if case .split(_, 0.9, _, _) = $0.layout { true } else { false } } == true }
        p.update()
        #expect(splitter.ratio == 0.9)
        p.window.firstResponder?.keyDown(with: arrow)
        #expect(ratio() == 0.9)
    }

    @Test func reconnectErrorOnce() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let session = try await s.connectFirst()
        let failure = s.store.reconnect(session: session.id)
        #expect(failure != nil)
        #expect(s.store.error == nil)
        let model = BannerModel()
        await model.perform(.reconnect, session: session.id, issue: 0, store: s.store)
        #expect(model.failure(for: session.id) == failure)
        #expect(s.store.error == nil)
    }

    @Test func tabLayoutOnlyRevealsPreviouslyVisibleSelection() {
        let visible = CGRect(x: 120, y: 0, width: 60, height: 24)
        let clipped = CGRect(x: 160, y: 0, width: 60, height: 24)
        #expect(TabBar.displaced(from: visible, to: clipped, width: 200))
        #expect(!TabBar.displaced(from: clipped, to: clipped.offsetBy(dx: 10, dy: 0), width: 200))
        #expect(!TabBar.displaced(from: visible, to: visible.offsetBy(dx: 5, dy: 0), width: 200))
    }

    @Test func tabRowScrollsRatherThanGrows() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let width = { (view: AnyView, proposed: CGFloat) in
            NSHostingController(rootView: view.environment(s.fixture.model.settings).environment(WindowState()))
                .sizeThatFits(in: CGSize(width: proposed, height: 400)).width
        }
        for _ in 0..<31 { s.store.openLocal() }
        try await s.fixture.waitUntil { s.store.snapshot.tabs.count == 31 }
        let tabs = AnyView(TabBar(store: s.store))
        #expect(width(tabs, 10_000) > 600)
        #expect(width(tabs, 600) <= 600)
    }

    @Test func allSessionsListsEverySessionInTabOrderAndFocusesThePick() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let ssh = try await s.connectFirst()
        let local = try await s.connected(s.store.openLocal())
        let split = try #require(s.store.split(session: ssh.id, axis: .horizontal))
        _ = try await s.connected(split)
        let all = TabBar.allSessions(s.store.snapshot)
        #expect(all.map(\.value) == [ssh.id, split, local.id])
        #expect(all.map(\.identifier) == [ssh.id, split, local.id].map { "all-sessions-\($0)" })
        guard case .ssh(_, let name) = try #require(s.session(ssh.id)).target else {
            Issue.record("not an SSH session")
            return
        }
        #expect(all.map(\.detail) == [name, name, nil])
        #expect(all.map(\.badge) == [2, 2, nil])
        #expect(all.last?.dot == .symbol(.terminalWindow, .textSecondary))
        #expect(all.map(\.title) == [try #require(s.session(ssh.id)).title, try #require(s.session(split)).title, local.title])
        #expect(all.allSatisfy { $0.dot != nil })
        #expect(all[0].title == all[1].title && all[0].title != all[2].title)
        let tab = try #require(s.store.snapshot.tabs.firstIndex { $0.leaves.contains(ssh.id) }) + 1
        #expect(all.map(\.spoken) == ["Tab \(tab), pane 1", "Tab \(tab), pane 2", ""])
        s.store.focus(session: local.id)
        try await s.fixture.waitUntil { s.store.focusedSession?.id == local.id }
    }

    @Test func theCacheFollowsEachViewsGrid() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let cache = s.cache()
        let session = try await s.connected(s.store.openLocal())
        let view = cache.view(for: session)
        #expect(cache.grids[session.id] == nil)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = view
        view.layoutSubtreeIfNeeded()
        let grid = try #require(cache.grids[session.id])
        #expect(grid.cols > 0 && grid == view.grid)
        view.setFrameSize(NSSize(width: 320, height: 400))
        view.layoutSubtreeIfNeeded()
        #expect(try #require(cache.grids[session.id]).cols < grid.cols)
        s.store.closeSession(session: session.id)
        cache.prune(keeping: s.store.snapshot.sessions)
        #expect(cache.grids[session.id] == nil)
    }

    @Test func autoPrune() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let cache = s.cache()
        let kept = try await s.connected(s.store.openLocal())
        let closed = try await s.connected(s.store.openLocal())
        let keptView = cache.view(for: kept)
        let closedView = cache.view(for: closed)
        s.fixture.app.sessions().closeSession(session: closed.id)
        try await s.fixture.waitUntil { cache.count == 1 }
        #expect(closedView.closes == 1)
        #expect(closedView.releases == 1)
        #expect(cache.view(for: kept) === keptView)
        #expect(keptView.closes == 0)
    }

    @Test func closeCountedOnce() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let cache = s.cache()
        let closed = try await s.connected(s.store.openLocal())
        let view = cache.view(for: closed)
        s.store.closeSession(session: closed.id)
        cache.prune(keeping: s.store.snapshot.sessions)
        #expect(view.closes == 1)
        view.close()
        try await Task.sleep(for: .milliseconds(50))
        #expect(view.closes == 1)
        #expect(view.releases == 1)
    }

    @Test func renderedBannerAndMarker() async throws {
        let p = try await SearchTests.Page.make()
        defer { p.fixture.model.shutdown() }
        let id = p.store.connect(connection: try await p.fixture.firstConnectionID)
        try await p.fixture.waitUntil { p.store.focusedSession?.status == .connected }
        let theme = p.fixture.model.settings.theme
        let swatch = { (name: ThemeColorName) -> [Int] in
            let view = NSHostingView(rootView: Rectangle().fill(theme.color(name)).frame(width: 8, height: 8))
            return Self.pixel(Self.render(view, size: NSSize(width: 8, height: 8)), x: 4, y: 4)
        }
        let (panel, warn) = (swatch(.panel), swatch(.statusWarn))
        let terminalTop = { () throws -> Int in
            let terminal = try #require(Self.descendants(of: p.hosting).first { $0 is TerminalView })
            let frame = terminal.convert(terminal.bounds, to: nil)
            return Int(p.hosting.bounds.height - frame.maxY)
        }
        let warned = { (bitmap: NSBitmapImageRep, bottom: Int) in
            let toolbar = ((0..<bottom).first { Self.pixel(bitmap, x: 2, y: $0).last == 255 } ?? bottom) + 1
            return (toolbar..<bottom).contains { y in (0..<Int(p.hosting.bounds.width)).contains { Self.near(Self.pixel(bitmap, x: $0, y: y), warn, 20) } }
        }
        p.update()
        let connected = Self.render(p.hosting)
        #expect(!warned(connected, try terminalTop()))

        #expect(p.fixture.app.mockDisconnect(session: id))
        try await p.fixture.waitUntil { p.store.focusedSession?.interrupted == true }
        let session = try #require(p.store.focusedSession)
        guard case .disconnected = session.status else {
            Issue.record("session is not disconnected")
            return
        }
        #expect(session.canReconnect)
        await Self.drain()
        p.update()
        let page = Self.render(p.hosting)
        let row = Int(CGFloat(theme.metrics.h32).rounded(.up))
        let terminal = try #require(Self.descendants(of: p.hosting).first { $0 is TerminalView })
        let end = p.hosting.bounds.height - terminal.convert(terminal.bounds, to: nil).minY
        let bottom = Int(end)
        #expect(terminal.alphaValue < 1)
        #expect(Self.near(Self.pixel(page, x: 2, y: bottom + row / 2), panel, 3))
        #expect(warned(page, bottom + row))

        let banner = { (session: SessionView) in
            let view = NSHostingView(rootView: StatusBanner(session: session, store: p.store).frame(width: p.hosting.bounds.width)
                .environment(p.fixture.model.settings).environment(WindowState()))
            return Self.render(view, size: NSSize(width: p.hosting.bounds.width, height: CGFloat(row)))
        }
        var plain = session
        plain.canReconnect = false
        let (withButton, without) = (banner(session), banner(plain))
        let width = Int(p.hosting.bounds.width)
        let columns = (0..<width).filter { x in (0..<row).contains { !Self.near(Self.pixel(withButton, x: x, y: $0), Self.pixel(without, x: x, y: $0), 3) } }
        #expect(!columns.isEmpty)
        let drawn = columns.allSatisfy { x in
            (1..<row - 1).allSatisfy { Self.near(Self.pixel(page, x: x, y: end + CGFloat($0)), Self.pixel(withButton, x: x, y: $0), 3) }
        }
        #expect(drawn)
    }

    @Test func otherTabUnchanged() async throws {
        let p = try await SearchTests.Page.make()
        defer { p.fixture.model.shutdown() }
        let a = try await p.open(fed: "")
        let b = try #require(p.store.split(session: a, axis: .horizontal))
        let first = try #require(p.store.activeTab).id
        let c = p.store.openLocal()
        try await p.fixture.waitUntil { p.store.snapshot.sessions.allSatisfy { $0.status == .connected } }
        p.store.selectTab(tab: first)
        p.update()
        #expect(p.store.activeTab?.focused == b)
        p.registry.register(.focusNextPane) {
            guard let tab = p.store.activeTab else { return }
            p.store.focus(session: p.store.sessions.neighbour(session: tab.focused, forward: true))
        }
        for id in [a, b, c] { _ = p.fixture.app.mockOutbound(session: id) }
        let chord = try #require(p.registry.handled(in: p.fixture.model.settings).first { $0.action == .focusNextPane })
        #expect(chord.keyEquivalent == "]" && chord.modifierFlags == .command)
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: p.window.windowNumber,
            context: nil, characters: "]", charactersIgnoringModifiers: "]", isARepeat: false, keyCode: 30
        )!
        #expect(!p.window.performKeyEquivalent(with: event))
        p.registry.perform(chord.action)
        p.update()
        #expect(p.store.activeTab?.focused == a)
        let focused = try #require(p.window.firstResponder as? TerminalView)
        #expect(focused.sessionID == a)
        focused.keyDown(with: NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: p.window.windowNumber, context: nil,
            characters: "7", charactersIgnoringModifiers: "7", isARepeat: false, keyCode: 26
        )!)
        #expect(String(decoding: p.fixture.app.mockOutbound(session: a), as: UTF8.self) == "7")
        #expect(p.fixture.app.mockOutbound(session: b).isEmpty)
        #expect(p.fixture.app.mockOutbound(session: c).isEmpty)
    }

    @Test func bannerStateKeyedBySession() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let failing = try await s.connectFirst()
        let other = try await s.connected(s.store.openLocal())
        let model = BannerModel()
        await model.perform(.reconnect, session: failing.id, issue: 0, store: s.store)
        #expect(model.failure(for: failing.id) != nil)
        #expect(model.failure(for: other.id) == nil)
    }

    private static func drain() async {
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
    }

    private static func render(_ view: NSView, size: NSSize) -> NSBitmapImageRep {
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        return render(view)
    }

    private static func render(_ view: NSView) -> NSBitmapImageRep {
        view.layoutSubtreeIfNeeded()
        let bitmap = view.bitmapImageRepForCachingDisplay(in: view.bounds)!
        view.cacheDisplay(in: view.bounds, to: bitmap)
        return bitmap
    }

    private static func pixel(_ bitmap: NSBitmapImageRep, x: Int, y: Int) -> [Int] { pixel(bitmap, x: x, y: CGFloat(y)) }

    private static func pixel(_ bitmap: NSBitmapImageRep, x: Int, y: CGFloat) -> [Int] {
        let scale = bitmap.pixelsWide / Int(bitmap.size.width)
        guard let color = bitmap.colorAt(x: x * scale, y: Int((y * CGFloat(scale)).rounded()))?.usingColorSpace(.sRGB) else { return [] }
        return [color.redComponent, color.greenComponent, color.blueComponent, color.alphaComponent].map { Int(($0 * 255).rounded()) }
    }

    private static func near(_ a: [Int], _ b: [Int], _ tolerance: Int) -> Bool {
        a.count == b.count && zip(a, b).allSatisfy { abs($0 - $1) <= tolerance }
    }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}
