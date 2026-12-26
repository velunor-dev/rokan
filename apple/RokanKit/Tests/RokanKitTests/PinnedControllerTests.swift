import AppKit
import os
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor final class PinScene {
    let fixture: Fixture
    let stores: Stores
    var hosts: [TestStatusHost] = []
    var raised: [AppPage?] = []
    var opened: [String] = []
    let monitor = StubMonitor()
    var focused: [String] = []
    var connections: [String] = []
    var connectResult = "session"
    var files = 0
    lazy var controller = PinnedController(model: fixture.model, stores: stores, actions: PinnedActions(
        raise: { [unowned self] in raised.append($0) }, focus: { [unowned self] in focused.append($0) },
        connect: { [unowned self] in connections.append($0); return connectResult }, showFiles: { [unowned self] in files += 1 }
    )) { [unowned self] in
        let host = TestStatusHost()
        hosts.append(host)
        return host
    }

    init(count: Int = 1, failed: Bool = false) async throws {
        fixture = try await Fixture.make(.showcase)
        if failed { fixture.app.mockFailNext(call: MockCall.startPin) }
        for id in Fixture.Showcase.hosts.prefix(count) { try await fixture.app.pins().pin(connection: id) }
        let pins = fixture.app.pins()
        try await fixture.waitUntil {
            pins.state().rows.allSatisfy { $0.state == (failed ? .failed : .live) }
        }
        stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge, monitor: monitor)
        controller.onOpen = { [unowned self] in opened.append($0) }
    }

    func close() {
        for host in hosts.reversed() { host.close() }
        fixture.model.shutdown()
    }

    var names: [String] { stores.pins.snapshot.rows.map(\.name) }
    var active: [TestStatusHost] { hosts.filter { !$0.removed } }
}

@MainActor struct PinnedControllerTests {
    @Test func storeForwardsEditsErrorsAndRetry() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let pins = stores.pins, ids = Fixture.Showcase.hosts
        fixture.app.mockFailNext(call: MockCall.startPin)
        try await pins.pin(ids[0]).get()
        try await fixture.waitUntil { pins.snapshot.rows.first?.state == .failed }
        pins.retry(ids[0])
        try await fixture.waitUntil { pins.snapshot.rows.first?.state == .live }
        try await pins.pin(ids[1]).get()
        try await pins.move(ids[1], to: 0).get()
        #expect(pins.snapshot.rows.map(\.connection) == [ids[1], ids[0]])
        let metrics = pins.snapshot.metrics
        if case .success = await pins.setMetrics([]) { Issue.record("Empty metrics must fail") }
        #expect(pins.snapshot.metrics == metrics)
    }

    @Test func createsOneHostPerPinInReverseCreationOrder() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        #expect(s.hosts.compactMap(\.toolTip) == Array(s.names.reversed()) && s.hosts.count == 2)
        s.hosts.first?.clicked?()
        #expect(s.opened == [Fixture.Showcase.hosts[1]])
    }

    @Test func reorderRebuildsAndRemovesOld() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        let old = s.hosts
        let click = old.first?.clicked
        try await s.fixture.app.pins().movePin(connection: Fixture.Showcase.hosts[1], to: 0)
        try await s.fixture.waitUntil { s.hosts.count == 4 }
        #expect(old.allSatisfy(\.removed) && s.active.compactMap(\.toolTip) == Array(s.names.reversed()))
        click?()
        #expect(s.opened.isEmpty)
    }

    @Test func unpinRemovesHost() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        try await s.stores.pins.unpin(Fixture.Showcase.hosts[0]).get()
        try await s.fixture.waitUntil { s.hosts.count == 3 && s.active.count == 1 }
        #expect(s.active.first?.toolTip == s.names.first)
    }

    @Test func titleToolTipAndLengthFollowShowNamesAndStyle() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let host = try #require(s.hosts.first)
        let id = Fixture.Showcase.hosts[0]
        try await s.stores.editor.open(id: id, group: nil).get()
        s.stores.editor.setText(field: .name, value: "Production")
        _ = try await s.stores.editor.save().get()
        try await s.stores.pins.setShowNames(true).get()
        try await s.fixture.waitUntil { host.title == "Product…" && host.toolTip == "Production" }
        #expect(host.length == NSStatusItem.variableLength)
        try await s.stores.pins.setShowNames(false).get()
        try await s.fixture.waitUntil { host.title == nil && host.length == NSStatusItem.squareLength }
        #expect(host.toolTip == "Production")
        try await s.stores.pins.setStyle(.number).get()
        try await s.fixture.waitUntil { host.length > 0 }
        let image = try #require(host.image)
        #expect(host.length >= image.size.width)
    }

    @Test func lockedNowBeforeNotificationHidesNamesAndClickRaisesOnly() async throws {
        let s = try await PinScene()
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        try await s.stores.pins.setShowNames(true).get()
        let host = try #require(s.hosts.first)
        let name = try #require(s.names.first)
        try await s.fixture.waitUntil { host.title == name }
        s.fixture.lockUnseen()
        #expect(!s.fixture.model.lock.locked)
        host.onAppearanceChange?()
        host.clicked?()
        #expect(s.opened.isEmpty && s.raised.count == 1 && s.raised[0] == nil)
        #expect(host.title == nil && host.toolTip == nil && host.labels.last?.contains(name) == false)
    }

    @Test func hideWhenLockedRemovesAndRestoresInOrder() async throws {
        let s = try await PinScene(count: 2)
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        try await s.stores.pins.setHideWhenLocked(true).get()
        let old = s.hosts
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.active.isEmpty }
        await s.fixture.model.unlock(password: "pw")
        try await s.fixture.waitUntil { s.active.count == 2 && s.active.first?.toolTip == s.names.last }
        #expect(old.allSatisfy(\.removed) && s.active.compactMap(\.toolTip) == Array(s.names.reversed()))
    }

    @Test func imageRebuiltOnlyWhenInputsChange() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let host = try #require(s.hosts.first)
        let image = try #require(host.image)
        let key = ObjectIdentifier(host)
        let draws = OSAllocatedUnfairLock(initialState: [ObjectIdentifier]())
        s.controller.onImageDraw = { id in draws.withLock { $0.append(id) } }
        let showNames = host.title == nil
        try await s.stores.pins.setShowNames(showNames).get()
        try await s.fixture.waitUntil { (host.title != nil) == showNames }
        #expect(host.image === image)
        #expect(draws.withLock { $0.isEmpty })
        try await s.stores.pins.setMetrics([.disk]).get()
        try await s.fixture.waitUntil { host.image !== image }
        #expect(draws.withLock { $0.isEmpty })
        _ = try #require(host.image?.tiffRepresentation)
        #expect(draws.withLock { $0 } == [key])
    }

    @Test(arguments: [PinStyle.rings, .bars]) func redrawsAtEmptyAndFullBoundaries(style: PinStyle) async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        let pins = fixture.app.pins()
        try await pins.pin(connection: id)
        try await pins.setStyle(style: style)
        try await pins.setMetrics(metrics: [.cpu])
        try await fixture.waitUntil { pins.state().rows.first?.state == .live }

        let monitor = StubMonitor()
        func setCPU(_ value: UInt16) {
            monitor.script { $0.state.hosts = [usage(id, cpu: value)] }
        }
        setCPU(style == .rings ? 1 : 983)
        let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge, monitor: monitor)
        let host = TestStatusHost()
        defer { host.close() }
        let actions = PinnedActions(raise: { _ in }, focus: { _ in }, connect: { _ in "" }, showFiles: {})
        let controller = PinnedController(model: fixture.model, stores: stores, actions: actions) { host }
        defer { withExtendedLifetime(controller) {} }
        let original = try #require(host.image)

        let endpoint: UInt16 = style == .rings ? 0 : 1000
        setCPU(endpoint)
        stores.monitor.refresh()
        #expect(await eventually { host.image !== original })
        let expected = PinIcon(alert: fixture.model.settings.theme.nsColor(.statusAlert))
            .render(state: .live, usage: usage(id, cpu: endpoint), style: style, metrics: [.cpu], appearance: host.appearance)
        let pixels = try #require(expected.tiffRepresentation)
        #expect(host.image?.tiffRepresentation == pixels)
    }

    @Test func appearanceChangeRebuildsImage() async throws {
        let s = try await PinScene()
        defer { s.close() }
        let host = try #require(s.hosts.first)
        let image = try #require(host.image)
        host.appearance = NSAppearance(named: .darkAqua)!
        #expect(host.image !== image)
    }

    @Test func languageChangeUpdatesLabel() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await PinScene()
            defer { s.close() }
            let host = try #require(s.hosts.first)
            let english = try #require(host.labels.last)
            try await s.fixture.model.settings.setLanguage(.tag(tag: "zh-Hans"))
            try await s.fixture.waitUntil { host.labels.last != english }
            #expect(host.labels.last?.contains(s.names[0]) == true)
            try await s.fixture.model.settings.setLanguage(.tag(tag: "en"))
        }
    }
}
