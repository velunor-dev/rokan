// Tests what the view of the topology does with the pointer, the keyboard and the claim. What stands in it, where, and what
// an arrow key reaches has its tests in the core.
//
// AppKit follows the mouse for the whole process: a click in the window of another suite is lost while a button is held here.
// So from the press to the release nothing is awaited. `turn` runs the loop meanwhile, which does not run other tests.
//
// The labels count as settled once none has moved for longer than a frame takes. A menu takes the keys a little after
// it is there, so throughMenu waits for the first responder to change. fillTray makes the names so long that the tray
// is narrower than its three hosts. rightClick goes through the application, so that what watches its events takes
// part.
// No test sends the hover over a dot: whether a hosted view takes a synthetic one depends on what the computer is
// doing.
import AppKit
import Carbon.HIToolbox
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension StoreScene {
    static let connected = ["prod-web-01", "prod-web-02", "prod-db-01", "test-api-01", "nas-home"]

    static func topology(_ scene: MockTunnelScene = .topology) async throws -> StoreScene {
        let s = try await make(kind: TunnelApp.self)
        #expect(await s.fixture.app.mockTunnels(scene: scene))
        for host in connected { s.stores.sessions.connect(connection: try s.id(host)) }
        s.show(HStack(spacing: 0) {
            TopologyView(actions: s.actions).frame(width: 700)
            HostInspectorPanel().frame(width: 300)
        }.frame(height: 520))
        try await s.fixture.waitUntil(seconds: 8) {
            s.commitFrame()
            return !s.net.loading && (s.net.hosts + s.net.idle).filter(\.connected).count == connected.count
        }
        try await s.settled()
        s.recorder.calls.withLock { $0.removeAll() }
        return s
    }

    func settled() async throws {
        var places: [String: NSRect] = [:], since = ContinuousClock.now
        let still = await eventually(within: .seconds(8)) {
            commitFrame()
            let now = Dictionary(uniqueKeysWithValues: net.links.compactMap { link in element(label(link)).map { (label(link), AX.frame($0)) } })
            if now != places { (places, since) = (now, .now) }
            return now.count == net.links.count && since.duration(to: .now) > .milliseconds(150)
        }
        try #require(still, "missing: \(net.links.map(label).filter { places[$0] == nil }), or still moving")
    }

    var store: TunnelStore { fixture.model.tunnels }
    var net: Topology { store.topology(stores.hosts.shown()) }
    var panels: [String] {
        Panels.list(
            page: .overview, activity: stores.activity, hosts: stores.hosts, forwards: stores.forwards, transfers: stores.transfers,
            commands: stores.commands, files: stores.files, samples: [], tunnels: store
        ).map(\.id)
    }
    var chosen: TopologyLink? { net.links.first(where: \.selected) }
    var calls: [String] { recorder.calls.withLock { $0 } }

    func card(_ name: String) throws -> String { "topology-host-\(try id(name))" }

    func link(_ from: String, _ to: String) throws -> TopologyLink {
        let (from, to) = (try id(from), try id(to))
        return try #require(net.links.first { net.hosts[Int($0.ends.from)].connection == from && net.hosts[Int($0.ends.to)].connection == to })
    }

    func label(_ link: TopologyLink) -> String { "topology-link-\(link.key.a)-\(link.key.b)\(link.key.direct ? "-direct" : "")" }

    func place(_ id: String) throws -> NSRect {
        let frame = try #require(element(id).map(AX.frame))
        #expect(frame.width > 0)
        return self.frame.convertFromScreen(frame)
    }

    func edge(_ id: String) throws -> NSPoint {
        let place = try place(id)
        return NSPoint(x: place.maxX, y: place.midY)
    }

    func center(_ id: String) throws -> NSPoint {
        let place = try place(id)
        return NSPoint(x: place.midX, y: place.midY)
    }

    func turn(_ seconds: Double = 0.1) {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: seconds))
        commitFrame()
    }

    func pull(from start: NSPoint, to end: NSPoint) throws {
        try mouse(.leftMouseDown, at: start)
        for part in [0.3, 0.7, 1] {
            try mouse(.leftMouseDragged, at: NSPoint(x: start.x + (end.x - start.x) * part, y: start.y + (end.y - start.y) * part))
            turn(0.01)
        }
    }

    func reach(_ name: String) async throws {
        store.update { $0.selectLink(key: nil) }
        stores.hosts.selected = stores.hosts.hosts.row(id: try id(name))
        try await until { net.hosts.contains { $0.selected } }
        #expect(frame.makeFirstResponder(hosting))
        frame.selectNextKeyView(nil)
        try await Task.sleep(for: .milliseconds(200))
        commitFrame()
        stores.hosts.selected = nil
        try await until { !net.hosts.contains { $0.selected } }
    }

    func throughMenu(_ open: () throws -> Void) async throws {
        let before = frame.firstResponder
        try open()
        try await until { menu && frame.firstResponder !== before }
        try key(0x1b, kVK_Escape)
        try await until { !menu }
    }

    func fillTray() async throws {
        change { StoreScene.lengthen(&$0) }
        try await until { try! place(try! card("pi-lab")).width > 250 }
    }

    nonisolated static func remove(_ host: String, from topology: inout Topology) {
        guard let index = topology.hosts.firstIndex(where: { $0.id == host }) else { return }
        topology.hosts.remove(at: index)
        topology.links = topology.links.filter { ![Int($0.ends.from), Int($0.ends.to)].contains(index) }.map {
            var link = $0
            if link.ends.from > index { link.ends.from -= 1 }
            if link.ends.to > index { link.ends.to -= 1 }
            return link
        }
    }

    nonisolated static func lengthen(_ topology: inout Topology) {
        for index in topology.idle.indices { topology.idle[index].name += " in the rack at the end of the corridor on the left" }
    }

    func scroller(tray: Bool) throws -> NSScrollView {
        try #require(hosting.testDescendants.compactMap { $0 as? NSScrollView }.first {
            ($0.documentView?.frame.width ?? 0) > $0.frame.width && ($0.frame.height < 60) == tray
        })
    }

    func scroll(under id: String) throws -> NSScrollView? {
        let place = try place(id)
        return hosting.testDescendants.compactMap { $0 as? NSScrollView }.first { scroll in
            let area = scroll.convert(scroll.bounds, to: nil)
            return area.minY <= place.midY && place.midY <= area.maxY && area.minX < 700
        }
    }

    func slide(_ scroll: NSScrollView, to x: CGFloat) {
        scroll.contentView.scroll(to: NSPoint(x: x, y: 0))
        scroll.reflectScrolledClipView(scroll.contentView)
        turn()
    }

    func seen(_ id: String, in scroll: NSScrollView) -> Bool {
        element(id).map { frame.convertToScreen(scroll.convert(scroll.bounds, to: nil)).insetBy(dx: -1, dy: -1).contains(AX.frame($0)) } == true
    }

    func picture(of id: String) throws -> Data {
        commitFrame()
        let place = hosting.convert(try place(id), from: nil)
        let bitmap = try #require(hosting.bitmapImageRepForCachingDisplay(in: place))
        hosting.cacheDisplay(in: place, to: bitmap)
        return try #require(bitmap.tiffRepresentation)
    }

    func change(_ change: @escaping @Sendable (inout Topology) -> Void) {
        recorder.changes.withLock { $0.topology = change }
        store.update { _ in }
        commitFrame()
    }

    func refuse(_ id: String) {
        change { topology in
            for index in topology.hosts.indices where topology.hosts[index].connection == id { topology.hosts[index].canForward = false }
        }
        turn()
    }

    func escape() throws {
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: frame.windowNumber,
            context: nil, characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: UInt16(kVK_Escape)
        ))
        NSApplication.shared.sendEvent(event)
        commitFrame()
    }

    func release(at point: NSPoint) throws {
        try mouse(.leftMouseUp, at: point)
        commitFrame()
    }
}

private struct Pages: View {
    let actions: HostActions
    @Environment(AppModel.self) private var app

    var body: some View { if app.page == .manage { ManagePage() } else { TopologyView(actions: actions) } }
}

private struct Unlocked<Content: View>: View {
    @ViewBuilder let content: Content
    @Environment(AppModel.self) private var app

    var body: some View { if !app.lock.locked { content } }
}

@MainActor @Suite(.serialized) struct TopologyTests {
    enum Drop: CaseIterable {
        case card, tray, ground, itself, escaped, refusing
    }

    @Test func aLineIsTakenWithinFivePointsAndTheGroundLetsGo() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let link = try s.link("prod-web-01", "prod-db-01")
        let box = try s.place(s.label(link))
        let line = NSPoint(x: box.maxX + 120, y: box.maxY - 11)
        for (away, taken) in [(4.9, true), (5.4, false), (-4.9, true), (-5.4, false)] {
            try s.click(at: NSPoint(x: line.x, y: line.y + away))
            try await s.until { (s.chosen?.key == link.key) == taken }
        }
        try s.click(s.label(link))
        try await s.until { s.chosen?.key == link.key }
        try s.click(try s.card("prod-web-02"))
        try await s.until { s.stores.hosts.selected?.name == "prod-web-02" && s.chosen == nil }
        try s.click(at: NSPoint(x: line.x, y: line.y - 40))
        try await s.until { s.stores.hosts.selected == nil }
    }

    @Test func aHostIsDraggedToOthersThatTakeAForward() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let (web, nas) = (try s.id("prod-web-01"), try s.id("nas-home"))
        try await s.reach("prod-web-01")
        let start = try s.edge(try s.card("prod-web-01"))
        for drop in Drop.allCases {
            if drop == .refusing {
                s.refuse(nas)
            }
            let (end, target): (NSPoint, String?) = switch drop {
            case .card: (try s.center(try s.card("nas-home")), nas)
            case .tray: (try s.center(try s.card("pi-lab")), try s.id("pi-lab"))
            case .ground: (NSPoint(x: start.x + 60, y: start.y + 160), nil)
            case .itself: (try s.center(try s.card("prod-web-01")), nil)
            case .escaped, .refusing: (try s.center(try s.card("nas-home")), nil)
            }
            try s.pull(from: start, to: end)
            if drop == .escaped { try s.escape() }
            #expect(s.calls == [], "\(drop)")
            try s.release(at: end)
            #expect(s.calls == (target.map { ["open \(web) \($0)"] } ?? []), "\(drop)")
            #expect((s.store.form != nil) == (target != nil), "\(drop)")
            s.store.update { $0.close() }
            s.recorder.calls.withLock { $0.removeAll() }
            s.commitFrame()
        }
        #expect(s.stores.hosts.selected == nil)
    }

    @Test func aChipIsDraggedFromTheTray() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let end = try s.center(try s.card("nas-home"))
        try s.pull(from: try s.center(try s.card("pi-lab")), to: end)
        try s.release(at: end)
        #expect(s.calls == ["open \(try s.id("pi-lab")) \(try s.id("nas-home"))"])
    }

    @Test func theDotIsTakenOutsideItsCard() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let scene = TopologyLayout().place(s.net, theme: s.fixture.model.settings.theme)
        for (away, taken) in [(-12.0, true), (12, true), (14, false)] {
            #expect(scene.grips(0, at: CGPoint(x: scene.grip(0).x + away, y: scene.grip(0).y)) == taken)
        }
        try await s.reach("prod-web-01")
        let edge = try s.edge(try s.card("prod-web-01"))
        let end = try s.center(try s.card("nas-home"))
        try s.pull(from: NSPoint(x: edge.x + 8, y: edge.y), to: end)
        try s.release(at: end)
        #expect(s.calls == ["open \(try s.id("prod-web-01")) \(try s.id("nas-home"))"])
    }

    enum End: CaseIterable {
        case deleted, replaced, refused, disconnected, locked, hidden, inactive
    }

    @Test(arguments: End.allCases) func aDragEndsWhenOneOfItsHostsOrItsViewIs(_ end: End) async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        let place = try s.center(try s.card("nas-home"))
        if end == .locked { try await s.fixture.app.setPassword(current: nil, newPassword: "pw") }
        try s.pull(from: try s.edge(try s.card("prod-web-01")), to: place)
        let held = { s.hosting.testDescendants.contains { $0 is TopologyDragHold.Hold } }
        #expect(held())
        switch end {
        case .deleted:
            let id = try s.id("prod-web-01")
            s.change { StoreScene.remove(id, from: &$0) }
        case .replaced:
            let (nas, lab) = (try s.id("nas-home"), try s.id("pi-lab"))
            s.change { topology in
                guard let index = topology.hosts.firstIndex(where: { $0.connection == nas }) else { return }
                (topology.hosts[index].id, topology.hosts[index].connection) = (lab, lab)
                topology.idle.removeAll { $0.connection == lab }
            }
            s.turn()
            #expect(s.element("topology-host-\(nas)") == nil)
            #expect(try s.center(try s.card("pi-lab")) == place)
        case .refused: s.refuse(try s.id("nas-home"))
        case .disconnected:
            s.change { topology in for index in topology.hosts.indices { topology.hosts[index].connected = false } }
        case .hidden: s.show(EmptyView())
        case .inactive: NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: s.frame)
        case .locked:
            s.fixture.lockUnseen()
            s.fixture.model.refresh()
        }
        s.turn()
        #expect(held() == (end == .disconnected))
        try s.mouse(.leftMouseDragged, at: NSPoint(x: place.x + 2, y: place.y))
        try s.release(at: place)
        let opened = s.calls.filter { $0.hasPrefix("open") }
        if end == .disconnected { return #expect(opened == ["open \(try s.id("prod-web-01")) \(try s.id("nas-home"))"]) }
        #expect(opened == [])
        if end == .hidden || end == .locked { return }
        try await s.settled()
        try await s.throughMenu { try s.rightClick(at: try s.center(try s.card("prod-web-02"))) }
        try s.click(try s.card("prod-web-02"))
        try await s.until { s.stores.hosts.selected?.name == "prod-web-02" }
    }

    @Test func aHostOutsideTheVisibleTrayIsNoTarget() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.fillTray()
        let place = try s.center(try s.card("test-worker-01"))
        #expect(place.x > 700)
        try s.pull(from: try s.center(try s.card("pi-lab")), to: place)
        try s.release(at: place)
        #expect(s.calls == [])
    }

    @Test(arguments: [false, true]) func theTargetIsWhatScrollingBringsUnderThePointer(tray: Bool) async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.fillTray()
        try await s.reach("prod-web-01")
        let next = tray ? "vps-tokyo" : "nas-home"
        let end = try s.center(try s.card(next))
        let way = tray ? end.x - (try s.center(try s.card("pi-lab"))).x : 100
        let place = NSPoint(x: end.x - way, y: end.y)
        try s.pull(from: try s.edge(try s.card("prod-web-01")), to: place)
        s.slide(try s.scroller(tray: tray), to: way)
        try s.release(at: place)
        #expect(s.calls == ["open \(try s.id("prod-web-01")) \(try s.id(next))"])
    }

    @Test func theKeysOfTheGraphDoNothingDuringADrag() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        let place = try s.center(try s.card("nas-home"))
        try s.pull(from: try s.edge(try s.card("prod-web-01")), to: place)
        try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try s.key(0xF735, 110)
        s.turn()
        #expect(!s.menu && s.stores.hosts.selected == nil && s.chosen == nil)
        try s.release(at: place)
        #expect(s.calls == ["open \(try s.id("prod-web-01")) \(try s.id("nas-home"))"])
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.name == "prod-web-01" }
    }

    @Test func otherMouseButtonsDoNothingDuringADrag() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        let place = try s.center(try s.card("nas-home"))
        try s.pull(from: try s.edge(try s.card("prod-web-01")), to: place)
        try s.rightClick(at: place)
        #expect(s.element("host-action-forward-to") == nil)
        try s.escape()
        try s.release(at: place)
        try s.rightClick(at: place)
        try await s.until { s.element("host-action-forward-to") != nil }
        #expect(s.calls == [])
    }

    @Test func theLineOnTopIsTheOneThatIsHit() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let edge = try s.edge(try s.card("prod-web-01"))
        let bundle = NSPoint(x: edge.x + 8, y: edge.y)
        let lines = s.net.links.filter { s.net.hosts[Int($0.ends.from)].name == "prod-web-01" }
        #expect(lines.count == 3)
        try s.click(at: bundle)
        try await s.until { s.chosen?.key == lines.last?.key }
        s.store.update { $0.selectLink(key: lines[0].key) }
        s.commitFrame()
        try s.click(at: bundle)
        try await Task.sleep(for: .milliseconds(100))
        #expect(s.chosen?.key == lines[0].key)
    }

    @Test func eachLineOfALabelIsTakenInItsOwnWidth() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let link = try s.link("prod-web-01", "prod-db-01")
        s.change { topology in
            for index in topology.links.indices where topology.links[index].key == link.key { topology.links[index].state?.text = "No answer from the target host" }
        }
        try await Task.sleep(for: .milliseconds(400))
        s.commitFrame()
        let place = try s.place(s.label(link))
        #expect(place.width > 130)
        try s.click(at: NSPoint(x: place.minX + 3, y: place.minY + 4))
        try await s.until { s.chosen?.key == link.key }
        try s.click(at: NSPoint(x: place.minX + 3, y: place.maxY - 3))
        try await s.until { s.chosen == nil }
        let narrow = try s.link("prod-web-01", "nas-home")
        let low = try s.place(s.label(narrow))
        try s.click(at: NSPoint(x: low.minX + 3, y: low.maxY - 3))
        try await s.until { s.chosen?.key == narrow.key }
        try s.click(at: NSPoint(x: low.minX + 3, y: low.minY + 4))
        try await s.until { s.chosen == nil }
    }

    @Test func unsavedHostsWithOneNameStayApartAndAreNoButtons() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let ids = [try s.id("prod-web-02"), try s.id("test-api-01")]
        s.change { topology in
            for index in topology.hosts.indices where ids.contains(topology.hosts[index].connection ?? "") {
                topology.hosts[index].connection = nil
                topology.hosts[index].name = "gateway"
                topology.hosts[index].canForward = false
            }
        }
        try await Task.sleep(for: .milliseconds(400))
        s.commitFrame()
        let cards = try ids.map { try #require(s.element("topology-host-\($0)")) }
        #expect(cards.map(AX.name) == ["gateway", "gateway"] && AX.frame(cards[0]) != AX.frame(cards[1]))
        #expect(cards.allSatisfy { AX.get($0, "accessibilityRole", legacy: "AXRole") as? String != "AXButton" })
        let saved = try #require(s.element(try s.card("prod-web-01")))
        #expect(AX.get(saved, "accessibilityRole", legacy: "AXRole") as? String == "AXButton")
    }

    @Test func theFocusGoesWithItsHost() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let nas = try s.id("nas-home")
        let selected = { (name: String) async throws in
            #expect(s.seen(try s.card(name), in: try #require(s.scroll(under: try s.card(name)))))
            try s.key(NSCarriageReturnCharacter, kVK_Return)
            try await s.until { s.stores.hosts.selected?.name == name }
            s.stores.hosts.selected = nil
        }
        try await s.reach("nas-home")
        s.change { topology in
            topology.idle += topology.hosts
            (topology.hosts, topology.links) = ([], [])
        }
        try await Task.sleep(for: .milliseconds(200))
        s.commitFrame()
        try await selected("nas-home")
        s.change { topology in
            topology.idle = []
        }
        try await Task.sleep(for: .milliseconds(200))
        s.commitFrame()
        try await selected("nas-home")
        s.change { StoreScene.remove(nas, from: &$0) }
        try await Task.sleep(for: .milliseconds(200))
        s.commitFrame()
        try await selected(s.net.hosts[0].name)
    }

    @Test(arguments: [false, true]) func whatHasTheKeyboardIsShownBeforeItIsUsed(tray: Bool) async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.fillTray()
        try await s.reach("prod-web-01")
        if tray { s.frame.selectNextKeyView(nil) }
        s.commitFrame()
        let name = tray ? "pi-lab" : "prod-web-01"
        let card = try s.card(name), scroll = try s.scroller(tray: tray)
        let hide = {
            try await Task.sleep(for: .milliseconds(200))
            s.slide(scroll, to: scroll.documentView!.frame.width - scroll.frame.width)
            #expect(!s.seen(card, in: scroll))
        }
        let shown = { try await s.until { s.seen(card, in: scroll) } }
        try await hide()
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await shown()
        #expect(s.stores.hosts.selected == nil)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.name == name }
        s.stores.hosts.selected = nil
        try await hide()
        try s.key(0xF735, 110)
        try await shown()
        #expect(!s.menu)
        try await s.throughMenu { try s.key(0xF735, 110) }
        try await hide()
        if tray { s.frame.selectPreviousKeyView(nil) } else { s.frame.selectNextKeyView(nil) }
        s.commitFrame()
        #expect(!s.seen(card, in: scroll))
        if tray { s.frame.selectNextKeyView(nil) } else { s.frame.selectPreviousKeyView(nil) }
        try await shown()
        s.change { topology in
            StoreScene.lengthen(&topology)
            topology.idle.reverse()
            for index in topology.links.indices {
                let ends = topology.links[index].ends
                topology.links[index].ends = TopologyEnds(from: ends.to, to: ends.from, both: ends.both)
            }
        }
        try await Task.sleep(for: .milliseconds(400))
        try await shown()
        #expect(scroll.contentView.bounds.minX > 0)
    }

    @Test func whatIsWiderThanTheTrayIsUsedAtTheSecondReturn() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        s.change { topology in
            for index in topology.idle.indices { topology.idle[index].name += String(repeating: " in the rack at the end of the corridor", count: 4) }
        }
        try await s.until { (try? s.place(try s.card("vps-tokyo")).width) ?? 0 > 700 }
        try await s.reach("prod-web-01")
        s.frame.selectNextKeyView(nil)
        s.commitFrame()
        try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try await Task.sleep(for: .milliseconds(200))
        let scroll = try s.scroller(tray: true)
        for end in [0, scroll.documentView!.frame.width - scroll.frame.width] {
            s.slide(scroll, to: end)
            try s.key(NSCarriageReturnCharacter, kVK_Return)
            try await Task.sleep(for: .milliseconds(200))
            #expect(s.stores.hosts.selected == nil)
            try s.key(NSCarriageReturnCharacter, kVK_Return)
            try await s.until { s.stores.hosts.selected?.name == "vps-tokyo" }
            s.stores.hosts.selected = nil
            try await Task.sleep(for: .milliseconds(200))
        }
    }

    @Test(arguments: [false, true]) func onlyItsOwnMoveBringsBackWhatHasTheKeyboard(tray: Bool) async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let fill = { @Sendable (topology: inout Topology) in
            StoreScene.lengthen(&topology)
            for index in topology.links.indices where topology.links[index].transport != nil {
                topology.links[index].transport = "QUIC on the long way round the corridor"
            }
        }
        s.change(fill)
        try await s.settled()
        try await s.reach("prod-web-01")
        if tray {
            s.frame.selectNextKeyView(nil)
        } else {
            try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
            try s.key(NSCarriageReturnCharacter, kVK_Return)
            try await s.until { s.chosen != nil }
        }
        try await Task.sleep(for: .milliseconds(200))
        s.commitFrame()
        let width = { try s.chosen.map { try s.place(s.label($0)).width } }
        let before = try width()
        let scroll = try s.scroller(tray: tray)
        let away = scroll.documentView!.frame.width - scroll.frame.width
        s.slide(scroll, to: away)
        #expect(!s.seen(try s.chosen.map(s.label) ?? s.card("pi-lab"), in: scroll))
        s.change { topology in
            fill(&topology)
            if tray {
                topology.idle[0].name += " side"
                topology.idle.swapAt(1, 2)
            } else {
                for index in topology.links.indices { topology.links[index].state?.text = "no answer 12345 ms" }
            }
        }
        try await Task.sleep(for: .milliseconds(400))
        s.commitFrame()
        if let before { #expect(try #require(try width()) > before) }
        #expect(scroll.contentView.bounds.minX == away)
        guard tray else { return }
        s.change { topology in
            fill(&topology)
            topology.idle.append(topology.idle.removeFirst())
            topology.idle[0].name += " side"
        }
        try await s.until { s.seen(try! s.card("pi-lab"), in: scroll) }
    }

    @Test func returnInTheTrayKeepsTheRing() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        s.frame.selectNextKeyView(nil)
        s.commitFrame()
        let name = s.net.idle[0].name
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.name == name }
        try await Task.sleep(for: .milliseconds(300))
        let ring = try s.picture(of: try s.card(name))
        try s.click(try s.card(name))
        try await Task.sleep(for: .milliseconds(300))
        #expect(try s.picture(of: try s.card(name)) != ring)
    }

    @Test func theKeyboardReachesHostsLinesAndTheTray() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.chosen?.key.a == (try? s.id("prod-web-01")) || s.chosen?.key.b == (try? s.id("prod-web-01")) }
        try s.key(NSLeftArrowFunctionKey, kVK_LeftArrow)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.name == "prod-web-01" && s.chosen == nil }
        s.frame.selectNextKeyView(nil)
        s.commitFrame()
        try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.name == s.net.idle[1].name }
        #expect(AX.name(try #require(s.element(s.label(s.net.links[0])))) == s.net.links[0].spoken)
    }

    @Test func theMenuKeyOpensTheMenuOfTheList() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        try await s.reach("prod-web-01")
        try s.key(0xF735, 110)
        try await s.press("host-action-forward-to")
        try await s.until { s.calls == ["open \(try! s.id("prod-web-01")) -"] }
    }

    @Test func theTopologyIsClaimedWhileItIsOnScreen() async throws {
        let s = try await StoreScene.make(kind: TunnelApp.self)
        defer { s.close() }
        let settings = s.fixture.model.settings
        s.show(Unlocked { OverviewPage() }.frame(width: 420, height: 700))
        var calls: [String] = []
        let expect = { (more: [String]) async throws in
            calls += more
            try await s.until { s.calls == calls }
        }
        try await s.press("overview-more")
        #expect(s.calls == [])
        try await s.press("overview-topology")
        try await expect(["topology true"])
        settings.setOverviewMode(.matrix)
        try await expect(["topology false"])
        settings.setOverviewMode(.topology)
        try await expect(["topology true"])
        s.window.visible = false
        try await expect(["topology false"])
        s.window.visible = true
        try await expect(["topology true"])
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        await s.fixture.model.lockApp()
        try await s.until { s.fixture.model.lock.locked }
        try await Task.sleep(for: .milliseconds(100))
        s.commitFrame()
        #expect(s.calls == calls || s.calls.last == "topology false")
        calls = s.calls
        await s.fixture.model.unlock(password: "pw")
        try await expect(["topology true"])
    }

    @Test func aViewThatTakesThePlaceOfAnotherKeepsTheClaim() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let link = s.net.links[0]
        s.store.update { $0.selectLink(key: link.key) }
        s.show(TopologyView(actions: s.actions).padding(1).frame(width: 700, height: 520))
        try await s.until { s.calls.contains("topology true") }
        try await Task.sleep(for: .milliseconds(100))
        #expect(!s.calls.contains("topology false") && s.chosen?.key == link.key)
    }

    @Test func theInspectorShowsTheLineOrTheHost() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let link = try s.link("prod-web-01", "prod-db-01")
        s.store.update { $0.selectLink(key: link.key) }
        try await s.press("topology-add")
        #expect(s.calls == ["open \(try s.id("prod-web-01")) \(try s.id("prod-db-01"))"])
        #expect(s.element("topology-detail") != nil && s.element("host-detail") == nil && s.panels.contains("host-detail"))
        s.stores.hosts.selected = s.stores.hosts.hosts.row(id: try s.id("prod-db-01"))
        try await s.until { s.element("host-detail") != nil && s.element("topology-detail") == nil }
    }

    @Test func bothDirectionsWithOneTitleStayApart() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let other = try s.id("prod-db-01")
        s.recorder.changes.withLock {
            $0.detail = { detail in
                var back = detail.groups[0]
                for index in back.rows.indices {
                    back.rows[index].port = "9\(back.rows[index].port)"
                    back.rows[index].connection = other
                    back.rows[index].show.action = .show(connection: other, key: back.rows[index].key)
                }
                detail.groups.append(back)
            }
        }
        s.store.update { $0.selectLink(key: try! s.link("prod-web-01", "prod-db-01").key) }
        let rows = { AX.all(in: s.frame).filter { AX.get($0, "accessibilityIdentifier") as? String == "topology-forward" } }
        try await s.until { rows().count == 2 }
        #expect(Set(rows().map(AX.name)).count == 2)
        let row = try #require(s.store.topologyDetail()?.groups[1].rows[0]), back = try #require(rows().first { AX.name($0).contains(row.port) })
        #expect(AX.perform(try #require(row.delete).text, on: back))
        #expect(s.recorder.acted.withLock { $0 } == [other])
        #expect(AX.perform(row.show.text, on: back))
        try await s.until { s.fixture.model.page == .manage }
        #expect(s.fixture.model.manage.jump?.host == other)
    }

    @Test func theTooltipOfTheTargetShowsACutSource() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let source = "2001:db8:85a3:8d3:1319:8a2e:370:7348/128"
        s.recorder.changes.withLock { $0.detail = { $0.groups[0].rows[0].source = source } }
        s.store.update { $0.selectLink(key: try! s.link("prod-web-01", "prod-db-01").key) }
        let help = { (id: String) in s.element(id).flatMap { AX.get($0, "accessibilityHelp", legacy: "AXHelp") as? String } }
        try await s.until { help("topology-forward") == "127.0.0.1:5432 · \(source)" }
        #expect(help("topology-forward-delete") != nil && help("topology-forward-delete")?.contains(source) == false)
    }

    @Test func aFaultyLineIsMendedFromTheInspector() async throws {
        let s = try await StoreScene.topology(.topologyFaults)
        defer { s.close() }
        s.store.update { $0.selectLink(key: try! s.link("prod-web-01", "nas-home").key) }
        try await s.until { s.element("topology-detail") != nil }
        let detail = try #require(s.store.topologyDetail())
        #expect(AX.texts(in: s.frame).contains { $0.contains(detail.banner!.title) })
        try await s.press("topology-route")
        #expect(s.window.route == detail.route && detail.route != nil)
        try await s.press("topology-forward-delete")
        let asked = if case .question = s.store.form?.stage { true } else { false }
        #expect(asked)
    }

    @Test func aForwardOfTheLineLeadsToItsPage() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        s.store.update { $0.selectLink(key: try! s.link("prod-web-01", "prod-db-01").key) }
        try await s.until { s.element("topology-forward") != nil }
        let show = try #require(s.store.topologyDetail()?.groups.first?.rows.first?.show.text)
        #expect(AX.perform(show, on: try #require(s.element("topology-forward"))))
        try await s.until { s.fixture.model.page == .manage }
        #expect(s.fixture.model.manage.jump?.0 == (try s.id("prod-web-01")))
    }

    @Test func aPlainForwardIsConfirmedOnThePageOfItsHost() async throws {
        let s = try await StoreScene.topology()
        defer { s.close() }
        let (api, db) = (try s.id("test-api-01"), try s.id("prod-db-01"))
        s.fixture.model.page = .overview
        s.show(Pages(actions: s.actions).modifier(ManagePresentation()).modifier(TunnelPresentation()))
        s.store.update { $0.openBetween(entry: api, target: db) }
        try await s.fixture.waitUntil(seconds: 8) { s.store.form?.services.isEmpty == false }
        s.store.update {
            $0.edit(change: .port(text: "2201"))
            $0.edit(change: .service(address: nil, port: 22))
            $0.edit(change: .via(via: .plain))
        }
        let sheet = { s.frame.attachedSheet }
        try await s.until { AX.find("tunnel-next", in: sheet()).map(AX.enabled) == true }
        AX.press(try #require(AX.find("tunnel-next", in: sheet())))
        try await s.until { s.fixture.model.page == .manage && s.stores.manage.snapshot.connection == api && s.stores.manage.section == .firewall }
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.firewallConfirmation != nil && AX.find("fw-confirm-confirm", in: sheet()) != nil }
    }

    @Test(arguments: [false, true]) func aLineGoesToItsNewPlaceUnlessMotionIsReduced(reduced: Bool) async throws {
        let s = try await StoreScene.make(kind: TunnelApp.self)
        defer { s.close() }
        let stroke = { (x: CGFloat) in
            TopologyStroke(points: [CGPoint(x: x, y: 0)], arrows: [CGPoint(x: x, y: 4)], right: [true], dots: [], box: CGRect(x: x, y: 0, width: 40, height: 22))
        }
        #expect(stroke(100).moved(from: stroke(0), by: 0.5) == stroke(50) && stroke(100).moved(from: stroke(0), by: 1) == stroke(100))
        let motion = Motion(tokens: s.fixture.model.settings.theme.motion, policy: .focused, reduceMotion: reduced)
        #expect((motion.move(motion.tokens.row) == nil) == reduced)
    }
}
