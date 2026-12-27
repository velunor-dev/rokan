// Tests where the route test is offered and how its dialog drives the core. RouteHostTests covers the real sheet.
// The mock reports a whole route at once, so a dialog that is open always has rows.
import AppKit
import Carbon.HIToolbox
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension StoreScene {
    static func routes(_ scenario: MockScenario = Fixture.showcase) async throws -> StoreScene {
        let scene = try await make(scenario)
        scene.fixture.app.mockRoutes(scene: .home)
        return scene
    }

    var store: RouteStore { fixture.model.route }

    func open(_ entry: RouteEntry) async throws {
        show(RouteSheet(entry: entry).id(UUID()))
        try await until { store.snapshot != nil && element("route-end") != nil }
    }

    func address() async throws {
        try await press("route-end")
        try await press("route-end-address")
        try await until { field("route-address")?.currentEditor() != nil }
        #expect(!AX.name(try #require(element("route-address"))).isEmpty)
    }
}

@MainActor @Suite(.serialized) struct RouteTests {
    private let a = Fixture.Showcase.hosts[0]
    private let b = Fixture.Showcase.hosts[1]
    private let forwards = Fixture.Showcase.forwards

    @Test func oneHostOpensTheTestFromItsMenus() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        let menu = { (ids: [String]) in s.stores.hosts.menu(ids: ids).map(\.action) }
        #expect(menu([a]).contains(.routeTest) && !menu([a, b]).contains(.routeTest))
        let actions = HostActions(
            model: s.fixture.model, pins: s.fixture.model.pins, hosts: s.stores.hosts, editor: s.stores.editor, keys: s.stores.keys,
            settings: s.fixture.model.settings, window: s.window, status: s.window.overviewStatus,
            confirmer: AnsweringConfirmer(true), pasteboard: s.pasteboard
        )
        await actions.perform(.routeTest, rows: [try #require(s.stores.hosts.hosts.row(id: b))])
        #expect(s.window.route == .host(connection: b))

        s.window.route = nil
        s.stores.hosts.selected = s.stores.hosts.hosts.row(id: a)
        s.show(HostInspectorPanel())
        try await s.press("host-detail-more")
        try await s.press("host-detail-route")
        try await s.until { s.window.route == .host(connection: a) }
    }

    @Test func aForwardWithOneTargetOpensTheTest() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        try await s.until { !s.stores.forwards.snapshot.loading }
        let menu = { (id: String) in s.stores.forwards.menu(id).map(\.action) }
        let dynamic = try #require(s.stores.forwards.snapshot.rows.first { $0.kind == .dynamic }).id
        #expect(menu(forwards[0]).contains(.routeTest) && !menu(dynamic).contains(.routeTest))
        let actions = ForwardActions(
            store: s.stores.forwards, window: s.window, status: PickStatus(), confirmer: AnsweringConfirmer(true),
            pasteboard: s.pasteboard, opener: RecordingOpener()
        )
        #expect(!actions.perform(.routeTest, dynamic) && s.window.route == nil)
        #expect(actions.perform(.routeTest, forwards[0]))
        #expect(s.window.route == .forward(id: forwards[0]))
    }

    @Test func aFirewallForwardOpensTheTestOnlyWithADestination() async throws {
        let s = try await StoreScene.routes(.management)
        defer { s.close() }
        s.stores.sessions.connect(connection: a)
        s.stores.manage.watch(a)
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.snapshot.status == .available }
        s.stores.manage.section = .firewall
        await s.stores.manage.refresh()
        s.stores.manage.showForwards(true)
        s.show(VStack(spacing: 0) { FirewallPage() })
        let show = { (address: String?) in
            guard var fw = s.stores.manage.firewall else { return }
            fw.forwards = [Forward(protocol: .tcp, port: 8443, source: nil, toAddress: address, toPort: 443)]
            s.stores.manage.sampleFirewall(fw)
            s.stores.manage.selectForward(.firewall(forward: fw.forwards[0]))
        }
        show(nil)
        try await s.until { s.element("fw-forward-delete") != nil }
        #expect(s.element("fw-forward-route") == nil)
        show("10.0.3.20")
        try await s.until { s.element("fw-forward-route") != nil }
        AX.press(try #require(s.element("fw-forward-route")))
        try await s.until { s.window.route == .firewall(connection: a, address: "10.0.3.20", port: 443, tcp: true) }
    }

    @Test func onlyFailedAndCutServerSessionsOfferTheTest() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        s.stores.sessions.connect(connection: a)
        try await s.until { s.stores.sessions.snapshot.sessions.first?.status == .connected }
        var session = try #require(s.stores.sessions.snapshot.sessions.first)
        session.dot = .busy
        session.canReconnect = true
        let shows = { (session: SessionView) async throws -> Bool in
            s.show(StatusBanner(session: session, store: s.stores.sessions).id(UUID()))
            try await s.until { s.element("banner-\(session.id)") != nil }
            return s.element("banner-route-\(session.id)") != nil
        }
        for status in [SessionStatus.connecting, .reconnecting(attempt: 1, inSecs: 5)] {
            session.status = status
            #expect(try await !shows(session))
        }
        for status in [SessionStatus.failed(message: "Timed out"), .disconnected(reason: "Reset")] {
            session.status = status
            s.window.route = nil
            #expect(try await shows(session))
            AX.press(try #require(s.element("banner-route-\(session.id)")))
            try await s.until { s.window.route == .terminal(connection: a) }
        }
        session.target = .local
        session.status = .failed(message: "No shell")
        #expect(try await !shows(session))
    }

    @Test func everyEntryReachesTheCoreAndClosingStopsBothRuns() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        try await s.until { !s.stores.forwards.snapshot.loading }
        for (entry, close) in [
            (RouteEntry.host(connection: a), "dialog-close"), (.forward(id: forwards[0]), "route-done"),
            (.firewall(connection: a, address: "10.0.3.20", port: 443, tcp: true), "dialog-close"), (.terminal(connection: a), "route-done"),
        ] {
            try await s.open(entry)
            try await s.press(close)
            try await s.until { s.fixture.app.route().snapshot() == nil }
            #expect(s.element("route-end") != nil, "Keep the content while the sheet leaves")
        }
        s.window.route = .host(connection: a)
        s.window.forgetInput()
        #expect(s.window.route == nil)
    }

    @Test func typedTextCountsOnReturnAndOnLeaving() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        try await s.open(.host(connection: a))
        try await s.address()
        try await s.type(" 8.8.8.8 ", into: "route-address")
        #expect(s.store.snapshot?.end == .host(connection: a))
        try s.enter("route-address")
        try await s.until { s.store.snapshot?.end == .address(text: "8.8.8.8") && s.element("route-address") == nil }
        #expect(s.element("route-swap").map(AX.enabled) == false)
        #expect(s.element("route-end").map(AX.value) == "8.8.8.8")

        try await s.address()
        #expect(s.field("route-address")?.stringValue == "8.8.8.8")
        try await s.type("1.1.1.1", into: "route-address")
        #expect(s.frame.makeFirstResponder(nil))
        try await s.until { s.store.snapshot?.end == .address(text: "1.1.1.1") && s.element("route-address") == nil }

        s.store.update { $0.setTcp(tcp: true) }
        try await s.type("8443", into: "route-port")
        #expect(s.store.snapshot?.port == "22")
        try s.enter("route-port")
        try await s.until { s.store.snapshot?.port == "8443" }
        try await s.type("99999", into: "route-port")
        #expect(s.frame.makeFirstResponder(nil))
        try await s.until { s.store.snapshot?.portValid == false }
        #expect(s.field("route-port")?.stringValue == "99999")
    }

    @Test func cardsAndRowsAreReadAsOneLineEach() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        #expect(s.fixture.app.mockAgent(connection: a, mode: .running))
        s.stores.sessions.connect(connection: a)
        try await s.fixture.waitUntil(seconds: 10) { s.fixture.model.bench.availability(a) == .ready }
        try await s.open(.host(connection: a))
        try await s.until { s.store.snapshot?.cards.allSatisfy { !$0.value.isEmpty } == true && s.element("route-card-back") != nil }
        let cards = try #require(s.store.snapshot).cards
        for (id, card) in zip(["route-card-out", "route-card-back"], cards) {
            let element = try #require(s.element(id))
            #expect(AX.selected(element) == (card.side == .out))
            #expect(AX.name(element).contains(card.value) && AX.name(element).contains(card.method))
        }
        let row = try #require(s.store.snapshot?.rows.first { $0.others > 0 })
        let read = AX.name(try #require(s.element("route-row-\(row.hop)")))
        #expect([row.hop, row.address, row.network, row.loss, row.average].allSatisfy(read.contains))
        #expect(!read.contains(row.jitter + " "))

        AX.press(try #require(s.element("route-card-back")))
        try await s.until { s.store.snapshot?.selected == .back }
        try await s.press("route-copy")
        #expect(s.pasteboard.copied == [s.fixture.app.route().copyText()])
        try await s.press("route-stop")
        try await s.until { s.store.snapshot?.running == false && s.element("route-restart") != nil }
        try await s.press("route-restart")
        try await s.until { s.store.snapshot?.running == true }
    }

    @Test func restartAndCopyAreDisabledWhereTheyWouldDoNothing() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        try await s.open(.host(connection: a))
        let shows = { (run: String, enabled: Bool) async throws in
            try await s.until { [run, "route-copy"].allSatisfy { s.element($0).map(AX.enabled) == enabled } }
        }
        for (end, tcp, port) in [(RoutePlace.local, false, "22"), (.host(connection: a), true, "0")] {
            s.store.update {
                $0.setEnd(place: .host(connection: a))
                $0.setTcp(tcp: false)
            }
            try await shows("route-stop", true)
            s.store.update { $0.stop() }
            try await shows("route-restart", true)
            s.store.update {
                $0.setEnd(place: end)
                $0.setPort(text: port)
                $0.setTcp(tcp: tcp)
            }
            try await shows("route-restart", false)
        }
    }

    @Test func anInstallationShowsWhereItWasStarted() async throws {
        let s = try await StoreScene.routes(.management)
        defer { s.close() }
        #expect(s.fixture.app.mockAgent(connection: b, mode: .absentFails))
        s.stores.sessions.connect(connection: b)
        try await s.fixture.waitUntil(seconds: 10) { s.fixture.model.bench.availability(b) == .needsAgent }
        try await s.open(.firewall(connection: b, address: "10.0.3.20", port: 443, tcp: true))
        try await s.until { s.element("route-install") != nil }
        #expect(s.element("route-copy") == nil && s.element("route-stop") == nil && s.element("route-card-out") == nil)
        s.store.update { $0.setPort(text: "0") }
        try await s.until { s.element("route-hint").map(AX.value) == s.store.snapshot?.hint?.text && s.store.snapshot?.hint != nil }
        s.store.update { $0.setPort(text: "443") }
        try await s.until { s.element("route-hint") == nil }

        #expect(s.fixture.app.mockHold(call: MockCall.agentInstall))
        try await s.press("route-install")
        try await s.until { s.element("route-installing") != nil && s.element("route-install") == nil }
        #expect(s.fixture.app.mockRelease(call: MockCall.agentInstall))
        try await s.fixture.waitUntil(seconds: 10) { s.store.snapshot?.missing?.failure != nil }
        try await s.until { s.element("route-failure").map(AX.value) == s.store.snapshot?.missing?.failure && s.element("route-install") != nil }

        try await s.press("dialog-close")
        #expect(s.fixture.app.mockAgent(connection: b, mode: .absent))
        s.stores.monitor.retry("agent", for: b)
        try await s.open(.host(connection: b))
        try await s.until { s.store.snapshot?.cards.last?.action == .installAgent }
        #expect(s.fixture.app.mockHold(call: MockCall.agentInstall))
        try await s.press("route-install")
        try await s.until { s.element("route-card-back").map(AX.value) == L("ui-in-progress") && s.element("route-install") == nil }
        #expect(s.element("route-card-out").map(AX.value) == "")
        #expect(s.fixture.app.mockRelease(call: MockCall.agentInstall))
        try await s.fixture.waitUntil(seconds: 10) { s.store.snapshot?.cards.last?.value.isEmpty == false }
        #expect(s.fixture.app.mockCalls(call: MockCall.agentInstall) == 2)
    }

    @Test func aRefusedUpdateShowsOnTheCardOfItsSideAndOnlyInItsDialog() async throws {
        let s = try await StoreScene.routes(.management)
        defer { s.close() }
        s.fixture.app.mockRoutes(scene: .refused)
        for host in [a, b] {
            #expect(s.fixture.app.mockAgent(connection: host, mode: .running))
            s.stores.sessions.connect(connection: host)
            try await s.fixture.waitUntil(seconds: 10) { s.fixture.model.bench.availability(host) == .ready }
        }
        #expect(s.fixture.app.mockPlugins(connection: a, scene: .running))
        s.stores.manage.watch(a)
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.snapshot.status == .available }
        await s.stores.manage.refresh()
        await s.stores.manage.wait(s.stores.manage.selectPlugin("postgresql"))
        let read = { ["route-card-out", "route-card-back"].map { s.element($0).map(AX.name) ?? "" } }
        for _ in 0..<2 {
            try await s.open(.host(connection: a))
            s.store.update { $0.setStart(place: .host(connection: b)) }
            try await s.fixture.waitUntil(seconds: 10) {
                s.store.snapshot?.cards.map(\.action) == [.updateAgent, .updateAgent] && AX.elements("route-install", in: s.frame).count == 2
            }
            let before = read()
            #expect(before.allSatisfy { !$0.isEmpty && !$0.contains("PostgreSQL") }, "A new dialog knows nothing of the last refusal")
            AX.press(try #require(AX.elements("route-install", in: s.frame).max { AX.frame($0).minX < AX.frame($1).minX }))
            try await s.until { read().last?.contains("PostgreSQL") == true }
            #expect(read().first == before.first)
            #expect(s.store.snapshot?.cards.last?.failure.map { read().last?.contains($0) == true } == true)
            try await s.press("dialog-close")
            try await s.until { s.store.snapshot == nil }
        }
    }

    @Test func aClickAndTheArrowsMoveOneRowAndAnotherTableBeginsAtTheTop() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        #expect(s.fixture.app.mockAgent(connection: a, mode: .running))
        s.stores.sessions.connect(connection: a)
        try await s.fixture.waitUntil(seconds: 10) { s.fixture.model.bench.availability(a) == .ready }
        s.window.size = CGSize(width: 960, height: 560)
        try await s.open(.host(connection: a))
        let hops = { s.store.snapshot?.rows.map(\.hop) ?? [] }
        let current = { hops().filter { s.element("route-row-\($0)").map(AX.selected) == true } }
        let visible = { (hop: String) in
            guard let table = s.element("route-table").map(AX.frame), let header = s.element("route-row-header").map(AX.frame),
                  let row = s.element("route-row-\(hop)").map(AX.frame) else { return false }
            return row.minY >= table.minY - 1 && row.maxY <= header.minY + 1
        }
        let last = { () async throws in
            try s.click("route-row-\(hops()[2])")
            for hop in hops().dropFirst(2) {
                try await s.until { current() == [hop] && visible(hop) }
                if hop != hops().last { try s.key(NSDownArrowFunctionKey, kVK_DownArrow) }
            }
            #expect(!visible(hops()[0]), "The window is too high for this test")
        }
        let begins = { () async throws in
            try await s.until { !hops().isEmpty && visible(hops()[0]) && !visible(hops().last!) && current().isEmpty }
            for _ in 0..<4 where current().isEmpty {
                s.frame.selectNextKeyView(nil)
                s.commitFrame()
            }
            try await s.until { current() == [hops()[0]] }
        }
        try await s.until { hops().count > 8 && visible(hops()[2]) }
        #expect(current().isEmpty, "Only a table with the focus shows its row")
        try await last()
        try s.key(NSUpArrowFunctionKey, kVK_UpArrow)
        try await s.until { current() == [hops()[hops().count - 2]] }

        AX.press(try #require(s.element("route-card-back")))
        try await s.until { s.store.snapshot?.selected == .back }
        try await begins()
        try await last()
        try await s.press("route-stop")
        try await s.press("route-restart")
        try await begins()
    }

    @Test func aCutAddressIsWholeInItsTooltip() async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        let row = { (address: String) in
            RouteRow(
                hop: "1", address: address, others: 0, addresses: "", network: "", end: false, silent: false, loss: "0%", lossWarning: false,
                lossless: true, average: "1", min: "1", max: "1", jitter: "0"
            )
        }
        let tooltips = { s.hosting.testDescendants.compactMap { ($0 as? TooltipTarget)?.text } }
        s.show(RouteTable(rows: [row("2001:db8:85a3:8d3:1319:8a2e:370:7348")]).frame(width: 832, height: 200))
        try await s.until { tooltips() == ["2001:db8:85a3:8d3:1319:8a2e:370:7348"] }
        s.show(RouteTable(rows: [row("192.0.2.1")]).frame(width: 832, height: 200))
        try await s.until { tooltips().isEmpty }
    }

    @Test func hostsTellTheirStateAndCardButtonsTheirDirection() async throws {
        let s = try await StoreScene.routes(.management)
        defer { s.close() }
        for host in [a, b] {
            #expect(s.fixture.app.mockAgent(connection: host, mode: host == a ? .running : .absent))
            s.stores.sessions.connect(connection: host)
        }
        try await s.fixture.waitUntil(seconds: 10) {
            s.fixture.model.bench.availability(a) == .ready && s.fixture.model.bench.availability(b) == .needsAgent
        }
        try await s.open(.host(connection: b))
        try await s.until { s.element("route-install") != nil }
        #expect(AX.name(try #require(s.element("route-install"))) == L("ui-manage-install") + ", " + L("route-back"))
        try await s.press("route-end")
        try await s.until { s.element("route-end-\(a)") != nil }
        let idle = try #require(s.store.snapshot?.ends.first { $0.connected == false }?.place.host)
        #expect(s.element("route-end-\(a)").map(AX.value) == L("ui-host-status-connected"))
        #expect(s.element("route-end-\(idle)").map(AX.value) == L("ui-host-status-idle"))
        #expect(s.element("route-end-local").map(AX.value) == "")
    }

    @Test(arguments: [CGSize(width: 1280, height: 740), CGSize(width: 1024, height: 600)])
    func theLargestScaleFitsASmallScreen(_ room: CGSize) async throws {
        let s = try await StoreScene.routes()
        defer { s.close() }
        try await s.fixture.model.settings.setUiScale(150)
        s.window.size = room
        s.frame.setContentSize(NSSize(width: 1400, height: 1000))
        try await s.open(.host(connection: a))
        s.store.update { $0.setTcp(tcp: true) }
        try await s.until { s.store.snapshot?.rows.isEmpty == false && s.element("route-port") != nil && s.element("route-row-1") != nil }
        s.hosting.sizingOptions = .intrinsicContentSize
        let size = s.hosting.intrinsicContentSize
        #expect(size.width > 0 && size.width <= room.width && size.height <= room.height)
        let content = s.frame.convertToScreen(s.hosting.convert(s.hosting.bounds, to: nil))
        let dialog = NSRect(x: content.midX - size.width / 2, y: content.midY - size.height / 2, width: size.width, height: size.height)
        let place = { (id: String) throws in try #require(s.element(id).map(AX.frame), "\(id)") }
        for id in ["dialog-close", "route-start", "route-swap", "route-end", "route-tcp", "route-port", "route-card-out", "route-copy", "route-stop", "route-done"] {
            #expect(try dialog.insetBy(dx: -1, dy: -1).contains(place(id)), "\(id)")
        }
        let table = try place("route-table")
        #expect(try place("route-row-1").width <= table.width && table.height >= 3 * CGFloat(s.fixture.model.settings.theme.metrics.h28))
        #expect(try place("route-networks").maxY <= table.minY)
        #expect(try abs(table.maxX - place("route-done").maxX) < 1, "The page and the footer end at the same edge")
        let page = try #require(s.hosting.testDescendants.lazy.compactMap { $0 as? NSScrollView }.first)
        let document = try #require(page.documentView)
        document.scroll(NSPoint(x: 0, y: document.isFlipped ? document.bounds.maxY - page.contentSize.height : 0))
        try await s.until { try! place("route-networks").minY >= place("route-done").maxY }
    }
}
