// Tests host detail presentation and monitor ownership across page changes.
// Select one host and focus a terminal on another to expose ordering bugs in SwiftUI lifecycle callbacks.
// The core reads the settings on screen every five seconds, so the test that expects no reading waits a little longer.
import AppKit
import Foundation
import Observation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Observable private final class Page {
    var overview = true
}

private struct Pages: View {
    let page: Page

    var body: some View {
        if page.overview {
            HostInspectorPanel()
        } else {
            VStack(spacing: 0) {
                MonitorPanel()
                ProcessesPanel()
            }
        }
    }
}

@MainActor struct HostInspectorTests {
    private let a = Fixture.Showcase.hosts[0]
    private let b = Fixture.Showcase.hosts[1]
    private let idle = Fixture.Showcase.hosts[2]

    private func rows(_ stores: Stores) -> [HostRow] {
        (0..<Int(stores.hosts.snapshot.shown)).compactMap { stores.hosts.row(at: $0) }
    }

    private func connected(_ fixture: Fixture, _ stores: Stores, _ ids: [String]) async throws -> [String: HostRow] {
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        for id in ids { stores.sessions.connect(connection: id) }
        try await fixture.waitUntil {
            ids.allSatisfy { id in
                rows(stores).contains { if $0.id == id, case .connected = $0.status { true } else { false } }
            }
        }
        return Dictionary(uniqueKeysWithValues: rows(stores).map { ($0.id, $0) })
    }

    @Test func aWindowsHostShowsItsDesktop() async throws {
        let (s, hosts) = try await windowsHosts()
        defer { s.close() }
        let host = hosts[0]
        #expect(s.element("host-detail-desktop-user") == nil)
        s.fixture.model.desktops.show([host], side: 256, by: "page")
        try await s.until { s.element("host-detail-desktop-user") != nil && s.element("host-detail-desktop-monitor-1") != nil }
        let texts = AX.texts(in: s.frame)
        #expect((0...3).filter { n in texts.contains { $0.contains(L("desktop-monitor", ["n": String(n)])) } } == [1, 2])
        #expect(!texts.contains { $0.contains(L("ui-nav-containers")) } && texts.contains { $0.contains(L("ui-host-resources")) })
        try await s.press("host-detail-preview")
        try await s.until { s.fixture.model.desktops.cards[host]?.state == .off }
        try await s.until { s.preview == false && s.element("host-detail-preview").map(AX.enabled) == true }
    }

    @Test func aSettingWithoutAnAnswerHasNoSwitch() async throws {
        let (s, _) = try await windowsHosts(answer: false) { #expect($0.fixture.app.mockHold(call: MockCall.desktopSettings)) }
        defer { s.close() }
        try await s.until { AX.texts(in: s.frame).contains(L("desktop-ai-setting")) }
        #expect(s.preview == nil && s.ai == nil, "It is not shown as off")
        #expect(s.fixture.app.mockRelease(call: MockCall.desktopSettings))
        try await s.until { s.preview == true && s.ai == false }
    }

    @Test func aFailedChangeOfAnotherHostIsToasted() async throws {
        let (s, hosts) = try await windowsHosts()
        defer { s.close() }
        s.window.toasts.attach(to: s.frame, settings: s.fixture.model.settings)
        #expect(s.fixture.app.mockHold(call: MockCall.allowDesktopUse))
        s.fixture.app.mockFailNext(call: MockCall.allowDesktopUse)
        try await s.press("host-detail-ai")
        try await s.until { s.ai == true }
        let name = try #require(s.stores.hosts.selected?.name)
        s.stores.hosts.selected = s.stores.hosts.hosts.row(id: hosts[1])
        try await s.until { s.ai == false }
        #expect(s.window.toasts.text == nil)
        #expect(s.fixture.app.mockRelease(call: MockCall.allowDesktopUse))
        try await s.until { s.window.toasts.text?.contains(name) == true && s.window.toasts.failed }
        #expect(s.ai == false && s.element("host-detail-desktop-error") == nil)
    }

    @Test func aRefusedAccessGoesBack() async throws {
        let (s, _) = try await windowsHosts()
        defer { s.close() }
        try await s.until { s.ai == false }
        #expect(s.fixture.app.mockHold(call: MockCall.allowDesktopUse))
        s.fixture.app.mockFailNext(call: MockCall.allowDesktopUse)
        try await s.press("host-detail-ai")
        try await s.until { ["ai", "preview"].allSatisfy { s.element("host-detail-\($0)").map(AX.enabled) == false } && s.ai == true }
        #expect(s.element("host-detail-desktop-error") == nil)
        #expect(s.fixture.app.mockRelease(call: MockCall.allowDesktopUse))
        try await s.until { s.ai == false && s.element("host-detail-ai").map(AX.enabled) == true }
        #expect(s.element("host-detail-desktop-error") != nil && s.window.toasts.text == nil)
    }

    @Test func aStoppedHostOffersToAllowAgain() async throws {
        let (s, hosts) = try await windowsHosts()
        defer { s.close() }
        let at = UInt64(Date.now.timeIntervalSince1970)
        #expect(s.fixture.app.mockDesktopAccess(host: hosts[0], access: DesktopAccess(allowed: false, stoppedAt: at)))
        try await s.fixture.waitUntil(seconds: 10) { s.commitFrame(); return s.element("host-detail-ai-again") != nil }
        #expect(s.ai == nil && AX.texts(in: s.frame).contains(desktopStopped(at: at)))
        try await s.press("host-detail-ai-again")
        try await s.until { s.ai == true && s.element("host-detail-ai").map(AX.enabled) == true }
        #expect(AX.texts(in: s.frame).contains(L("desktop-ai-note")))
    }

    @Test func anInstalledAgentHasItsAccessRead() async throws {
        let (s, hosts) = try await windowsHosts(.states, name: "pc-no-agent")
        defer { s.close() }
        let host = hosts[0]
        #expect(s.fixture.app.mockDesktopAccess(host: host, access: DesktopAccess(allowed: true, stoppedAt: nil)))
        #expect(s.stores.monitor.agent(connection: host)?.state == .absent && s.ai == nil)
        try await s.stores.monitor.installAgent(connection: host)
        try await s.fixture.waitUntil(seconds: 10) { s.commitFrame(); return s.ai == true }
    }

    @Test func aWindowsHostWithoutItsAgentHasNoDesktopSection() async throws {
        let (s, hosts) = try await windowsHosts(.states, name: "pc-agent-stopped")
        defer { s.close() }
        let host = hosts[0]
        #expect(s.stores.monitor.agent(connection: host)?.state == .stopped && s.fixture.model.desktops.has(host))
        s.fixture.model.desktops.show([host], side: 256, by: "page")
        try await s.until { s.fixture.model.desktops.cards[host]?.state == .agentStopped }
        #expect(!AX.texts(in: s.frame).contains { $0.contains(L("ai-desktop")) })
    }

    @Test(arguments: ["hide", "close", "lock", "other"]) func settingsOffScreenAreNotRead(way: String) async throws {
        let (s, hosts) = try await windowsHosts()
        defer { s.close() }
        switch way {
        case "hide": s.window.visible = false
        case "close": s.show(EmptyView())
        case "lock":
            try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
            await s.fixture.app.lock()
        default: s.stores.hosts.selected = s.stores.hosts.hosts.row(id: a)
        }
        try await s.until { s.fixture.model.desktops.settings(hosts[0]) == nil }
        let count = s.fixture.app.mockCalls(call: MockCall.desktopSettings)
        try await Task.sleep(for: .milliseconds(5_500))
        s.commitFrame()
        #expect(s.fixture.app.mockCalls(call: MockCall.desktopSettings) == count)
        guard way == "hide" else { return }
        s.window.visible = true
        try await s.until { s.preview != nil }
    }

    private func windowsHosts(
        _ scene: MockDesktopScene = .mixed, name: String? = nil, answer: Bool = true, _ change: (StoreScene) -> Void = { _ in }
    ) async throws -> (StoreScene, [String]) {
        let s = try await StoreScene.make()
        s.window.visible = true
        change(s)
        let all = try #require(await s.fixture.app.mockDesktops(scene: scene))
        let hosts = all.filter { name == nil || s.stores.hosts.hosts.row(id: $0)?.name == name }
        for host in hosts { s.stores.sessions.connect(connection: host) }
        s.stores.hosts.selected = s.stores.hosts.hosts.row(id: hosts[0])
        s.show(HostInspectorPanel().modifier(DesktopFailures()))
        try await s.fixture.waitUntil(seconds: 10) {
            s.commitFrame()
            guard name == nil else { return s.stores.monitor.agent(connection: hosts[0]) != nil }
            return hosts.prefix(2).allSatisfy(s.fixture.model.desktops.settable) && (!answer || s.preview != nil && s.ai != nil)
        }
        return (s, hosts)
    }

    @Test func theLastOpenSectionPushesCollapsedHeadingsToTheBottom() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let height = CGFloat(settings.theme.metrics.h32)
        var positions = [String: CGFloat]()
        let root = DetailSections(page: "terminal", order: DetailOrder(ids: ["cpu", "disk", "io"], closed: ["io"])) { id, open in
            PanelShell(title: id, embedded: true, expanded: open) {
                EmptyView()
            } content: {
                Color.clear.frame(height: height)
            }
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .named("fixture")).minY } action: { positions[id] = $0 }
        }
        .coordinateSpace(name: "fixture")
        .environment(settings)
        .environment(WindowState())
        let view = NSHostingView(rootView: root)
        view.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 500), styleMask: [], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = view
        defer {
            frame.contentView = nil
            frame.close()
        }
        try await fixture.waitUntil { positions.count == 3 }
        #expect(positions["cpu"] == 0)
        #expect(positions["disk"] == 2 * height)
        #expect(positions["io"] == 500 - height)
    }

    @Test func aConnectedHostGetsTilesAndAMonitorAndAnIdleOneNeither() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let rows = try await connected(fixture, stores, [a])
        let on = try #require(rows[a])
        let off = try #require(rows[idle])

        let live = HostInspectorModel(row: on, usage: nil)
        #expect(live.connected)
        #expect(live.actions == [.terminal, .files, .forward])
        #expect(live.session == .ssh(connection: a, name: on.name))

        let resting = HostInspectorModel(row: off, usage: nil)
        #expect(!resting.connected)
        #expect(resting.actions.isEmpty)
        #expect(resting.session == nil)
        let rig = MonitorRig()
        #expect(HostInspectorModel.target(resting.session, monitor: rig.store, visible: true) == nil)
        #expect(HostInspectorModel.target(live.session, monitor: rig.store, visible: true) == a)
        #expect(HostInspectorModel.target(live.session, monitor: rig.store, visible: false) == nil)
    }

    @Test func onlyConnectedHostsHaveASeparateActionRow() async throws {
        let scene = try await ShellScene.make()
        defer { scene.close() }
        AX.enable(true)
        defer { AX.enable(false) }
        let rows = try await connected(scene.fixture, scene.stores, [a])
        let metrics = scene.settings.theme.metrics
        var host = try #require(rows[idle])
        host.name = String(repeating: "long-name-", count: 20)
        scene.stores.hosts.selected = host
        try await scene.until { AX.find("host-detail-connect", in: scene.frame) != nil }
        let detail = try #require(AX.find("dock-trailing", in: scene.frame))
        let connect = try #require(AX.frame("host-detail-connect", in: scene.frame))
        let star = try #require(AX.frame("host-detail-favorite", in: scene.frame))
        #expect(connect.height == CGFloat(metrics.h24))
        #expect(AX.elements("host-detail-connect", in: scene.frame).count == 1)
        #expect(connect.midY == star.midY && connect.maxX <= star.minX)
        let sections = try #require(AX.all(in: detail).first { AX.get($0, "accessibilityRole") as? String == "AXScrollArea" })
        #expect(star.midY - AX.frame(sections).maxY == CGFloat(metrics.h44) / 2)

        scene.stores.hosts.selected = rows[a]
        try await scene.until { AX.find("host-detail-terminal", in: scene.frame) != nil }
        #expect(AX.find("host-detail-connect", in: scene.frame) == nil)
        let tiles = try ["terminal", "files", "forward"].map { try #require(AX.frame("host-detail-\($0)", in: scene.frame)) }
        #expect(tiles.allSatisfy { $0.midY == tiles[0].midY && $0.maxY <= star.minY })
    }

    @Test func actionLabelsFitTheInspector() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let theme = fixture.model.settings.theme
            for language in ["zh-Hans", "en", "ja", "ko", "ru"] {
                try await fixture.speaking(language) {
                    let gap = HostInspector.actionSpacing(theme)
                    let labels = ["ui-nav-terminal", "ui-panel-files", "ui-host-action-forward"]
                    let font = theme.font(.body, weight: .medium)
                    let widths = labels.map { ceil((L($0) as NSString).size(withAttributes: [.font: font]).width) }
                    let button = 2 * theme.spacing(2) + CGFloat(theme.metrics.icon) + gap
                    let total = widths.reduce(0, +) + 3 * button + 2 * gap + 2 * theme.spacing(3)
                    #expect(total <= 320 * CGFloat(theme.metrics.scale), "\(language)")
                }
            }
        }
    }

    @Test func leavingTheOverviewLeavesTheTerminalPanelsTheirTerminal() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let rows = try await connected(fixture, stores, [a, b])
        #expect(MonitorDisplay.connection(of: stores.sessions.focusedSession?.target) == b)
        let monitor = MonitorRig()
        let processes = ProcessesRig()
        let window = WindowState()
        let page = Page()
        stores.hosts.selected = rows[a]
        let root = Pages(page: page)
            .environment(fixture.model).environment(fixture.model.settings).environment(window).environment(stores.sessions)
            .environment(stores.hosts).environment(stores.editor).environment(stores.keys).environment(stores.forwards)
            .environment(monitor.store).environment(processes.store).environment(stores.containers).environment(stores.costs).environment(stores.plugins)
            .environment(\.confirmer, AnsweringConfirmer(true)).environment(\.pasteboard, RecordingPasteboard())
        let hosting = NSHostingView(rootView: root)
        hosting.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        defer {
            frame.contentView = nil
            frame.close()
        }
        func until(_ connection: String?, watch: String) async throws {
            try await fixture.waitUntil {
                hosting.layoutSubtreeIfNeeded()
                return monitor.store.connection == connection && processes.stub.watches.last == watch
            }
            for _ in 0..<3 {
                try await Task.sleep(for: .milliseconds(20))
                hosting.layoutSubtreeIfNeeded()
            }
            #expect(monitor.store.connection == connection)
            #expect(processes.stub.watches.last == watch)
        }

        try await until(a, watch: "watch \(a)")
        page.overview = false
        try await until(b, watch: "watch \(b)")
        page.overview = true
        try await until(a, watch: "watch \(a)")
        stores.hosts.selected = rows[idle]
        try await until(nil, watch: "unwatch")
    }

    @Test func theSystemPanelListsTheFocusedTerminalsHost() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let lines = { SystemPanel.lines(focused: stores.sessions.focusedSession?.target, hosts: stores.hosts, monitor: stores.monitor) }
        #expect(lines() == nil)
        _ = try await connected(fixture, stores, [a, b])
        let shown = try #require(lines())
        let row = try #require(stores.hosts.hosts.row(id: b))
        #expect(shown == hostDetails(row: row, usage: stores.monitor.usage[b]).lines)
        #expect(shown.map(\.id) == ["os", "kernel", "uptime", "auth", "jump", "tags", "last-used"])
        stores.sessions.openLocal()
        try await fixture.waitUntil { stores.sessions.focusedSession?.target == .local }
        #expect(lines()?.map(\.id) == ["uptime", "shell"])
    }

    @Test func headerIconsAreTheDesignsIconButtons() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let metrics = settings.theme.metrics
        #expect((metrics.iconSmall, metrics.h24) == (14 * metrics.scale, 24 * metrics.scale))
        let button = IconButton(icon: .star, boxed: true, labelID: "ui-host-action-favorite", identifier: "icon") {}
        let hosting = NSHostingView(rootView: button.environment(settings))
        let side = CGFloat(metrics.h24).rounded(.up)
        #expect(hosting.fittingSize == CGSize(width: side, height: side))
    }

    @Test func disconnectClosesTheHostsSessionsOnly() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        _ = try await connected(fixture, stores, [a, b, a])
        let of = { (id: String) in
            stores.sessions.snapshot.sessions.filter { MonitorDisplay.connection(of: $0.target) == id }.count
        }
        #expect(of(a) == 2)
        stores.hosts.disconnect(id: a)
        try await fixture.waitUntil { of(a) == 0 }
        #expect(of(b) == 1)
    }
}

extension StoreScene {
    var preview: Bool? { element("host-detail-preview").map { AX.value($0) == "1" } }
    var ai: Bool? { element("host-detail-ai").map { AX.value($0) == "1" } }
}
