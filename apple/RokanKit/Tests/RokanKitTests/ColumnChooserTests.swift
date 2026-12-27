// The column chooser over the pages that show the tables. A secondary click goes through the application, where the
// window's gesture recognizer sees it. Escape is sent as a key equivalent, as the chooser takes it without the focus.
import AppKit
import Carbon.HIToolbox
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct ColumnChooserTests {
    enum Place: String, CaseIterable {
        case overview, files, transfers, transfersPanel = "transfers-panel", forwards, forwardsPanel = "forwards-panel", processes, costs
    }

    private static let local = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-chooser").path

    private static func scene(_ place: Place) async throws -> StoreScene {
        let s = try await StoreScene.make()
        let transfers = s.stores.transfers
        switch place {
        case .overview: s.show(OverviewPage())
        case .files:
            _ = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0])
            s.show(FilesPanel().environment(s.stores.files).environment(transfers))
        case .transfers, .transfersPanel:
            #expect(s.fixture.app.mockLocal(path: local, size: 100))
            let folder = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0])
            #expect(await transfers.upload(at: folder, local: [local]).message == nil)
            s.show(Group { if case .transfers = place { TransfersPage() } else { TransfersPanel() } }.environment(transfers))
        case .forwards: s.show(ForwardsPage())
        case .forwardsPanel: s.show(ForwardsPanel())
        case .processes:
            let (monitor, rig, host) = (MonitorRig(), ProcessesRig(), Fixture.Showcase.hosts[0])
            rig.stub.script { $0.state = listing(host, .live, ["a1", "a2"].map { processRow($0) }) }
            s.stores.sessions.connect(connection: host)
            s.show(ProcessesPanel().environment(monitor.store).environment(rig.store))
        case .costs:
            #expect(await s.fixture.app.mockCosts(scene: .board))
            s.show(CostsPage())
        }
        try await s.until { header(s).map { $0.visibleRect.width > 200 && ($0.tableView?.numberOfRows ?? 0) > 0 } == true }
        return s
    }

    private static func header(_ s: StoreScene) -> ColumnHeaderView? {
        s.hosting.testDescendants.lazy.compactMap { $0 as? ColumnHeaderView }.first
    }

    @Test func itScrollsInAShortWindow() async throws {
        let s = try await Self.scene(.overview)
        defer { s.close() }
        s.frame.setContentSize(NSSize(width: 1000, height: 320))
        s.commitFrame()
        let header = try #require(Self.header(s)).convert(NSPoint(x: 40, y: 10), to: nil)
        try s.rightClick(at: header)
        try await s.until { s.element("columns-fit") != nil }
        let panel = AX.frame(try #require(s.element("overview-columns-panel")))
        let scroll = try #require(s.hosting.testDescendants.compactMap { $0 as? NSScrollView }.last)
        let viewport = s.frame.convertToScreen(scroll.convert(scroll.bounds, to: nil))
        let buttons = try ["columns-reset", "columns-fit"].map { AX.frame(try #require(s.element($0))) }
        #expect(s.frame.frame.contains(panel) && panel.contains(viewport))
        #expect(buttons.allSatisfy { $0.maxY < viewport.minY + 1 && s.frame.frame.contains($0) })
        #expect(viewport.maxX - buttons[1].maxX >= CGFloat(s.fixture.model.settings.theme.metrics.radius + 1))
        let document = try #require(scroll.documentView)
        #expect(document.frame.height > scroll.contentView.bounds.height + 100)
        #expect(s.frame.makeFirstResponder(nil))
        try s.key(0x1b, kVK_Escape)
        try await s.until { s.element("overview-columns-panel") == nil }
    }

    @Test(arguments: [MockDesktopScene.mixed, .only]) func itStaysWhileTheCardsComeAndGo(hosts: MockDesktopScene) async throws {
        let scene = try await DesktopCardsTests.Scene.make(hosts)
        let s = scene.s
        defer { s.close() }
        let heading = s.frame.convertFromScreen(AX.frame(try #require(s.element("desktops-heading"))))
        let point = NSPoint(x: heading.minX + 40, y: heading.midY)
        try await s.until { ContextClick.Click.find(at: point, in: s.hosting) != nil }
        try s.rightClick(at: point)
        let corner = {
            s.element("overview-columns-panel").map(AX.frame).flatMap { $0.width > 100 ? NSPoint(x: $0.minX, y: $0.maxY) : nil }
        }
        try await s.until { corner() != nil }
        let place = corner()
        for on in [false, true] {
            AX.press(try #require(s.element("columns-desktops")))
            try await s.until { (scene.hosts.snapshot.desktops > 0) == on && (s.element("desktops") != nil) == on }
            try await s.until { (s.element("columns-fit") != nil) == (!on || hosts == .mixed) }
            #expect(corner() == place)
        }
        try s.key(0x1b, kVK_Escape)
        try await s.until { s.element("overview-columns-panel") == nil }
    }

    @Test func aFloatingPanelCastsItsShadowFromItsShapeAlone() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        s.show(ScrollView { Text("Row").frame(height: 900) }.frame(width: 200, height: 200).floating())
        try await s.until { s.hosting.testDescendants.contains { $0 is NSScrollView } }
        s.commitFrame()
        let scroll = try #require(s.hosting.testDescendants.first { $0 is NSScrollView }?.layer)
        let above = sequence(first: scroll) { $0.superlayer }
        #expect(above.allSatisfy { $0.shadowOpacity == 0 })
        func layers(_ layer: CALayer) -> [CALayer] { [layer] + (layer.sublayers ?? []).flatMap(layers) }
        #expect(layers(try #require(s.hosting.layer)).contains { $0.shadowOpacity > 0 })
    }

    @Test func theContainersHeaderOffersItsColumns() async throws {
        let s = try await ShellScene.make(page: .containers)
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        try await s.until { s.stores.containers.visibleIDs.count > 1 && AX.texts(in: s.frame).contains(L("ui-container-ports")) }
        let title = { AX.all(in: s.frame).first { AX.name($0) == L("ui-container-ports") || AX.value($0) == L("ui-container-ports") } }
        let place = s.frame.convertFromScreen(AX.frame(try #require(title())))
        try await s.until { ContextClick.Click.find(at: NSPoint(x: place.midX, y: place.midY), in: s.hosting) != nil }
        for (shown, item) in [(false, "containers-column-5"), (true, "containers-columns-reset")] {
            for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] {
                NSApp.sendEvent(try #require(NSEvent.mouseEvent(
                    with: type, location: NSPoint(x: place.midX, y: place.midY), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: s.frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
                )))
            }
            try await s.until { AX.find(item, in: s.frame) != nil }
            AX.press(try #require(AX.find(item, in: s.frame)))
            try await s.until { AX.find(item, in: s.frame) == nil && (title() != nil) == shown }
        }
        let header = try #require(AX.find("containers-header", in: s.frame))
        #expect(AX.name(header) == L("ui-columns"))
        header.perform(NSSelectorFromString("accessibilityPerformShowMenu"))
        try await s.until { AX.find("containers-columns-reset", in: s.frame) != nil }
        AX.press(try #require(AX.find("containers-columns-reset", in: s.frame)))
        try await s.until { AX.find("containers-columns-reset", in: s.frame) == nil }
    }

    @Test func theKeyboardReachesTheContainersHeader() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        s.fixture.model.page = .containers
        s.show(ContainersPage().modifier(ContainerPresentation()))
        try await s.until { s.element("containers-header") != nil }
        #expect(s.frame.makeFirstResponder(nil))
        for _ in 0..<40 where s.element("containers-columns-reset") == nil {
            s.frame.selectNextKeyView(nil)
            for _ in 0..<5 { s.commitFrame(); try await Task.sleep(for: .milliseconds(10)) }
            try s.key(0xf735, kVK_ContextualMenu)
            for _ in 0..<5 { s.commitFrame(); try await Task.sleep(for: .milliseconds(10)) }
            if s.element("containers-columns-reset") == nil { try s.key(0x1b, kVK_Escape) }
        }
        #expect(s.element("containers-columns-reset") != nil)
    }

    @Test(arguments: Place.allCases) func aSecondaryClickOnTheHeaderOpensItAtThePointer(place: Place) async throws {
        let s = try await Self.scene(place)
        defer { s.close() }
        let (id, header) = ("\(place.rawValue)-columns-panel", try #require(Self.header(s)))
        let table = try #require(header.tableView)
        table.selectRowIndexes([table.numberOfRows - 1], byExtendingSelection: false)
        let state = { (table.selectedRowIndexes, table.tableColumns.map { table.indicatorImage(in: $0) }) }
        let before = state()
        let visible = header.convert(header.visibleRect, to: nil)
        for x in [visible.minX + 40, visible.maxX - 4] {
            let point = NSPoint(x: x, y: visible.midY)
            try s.rightClick(at: point)
            try await s.until { s.element(id).map { AX.frame($0).width > 100 } == true }
            let panel = s.frame.convertFromScreen(AX.frame(try #require(s.element(id))))
            #expect(s.hosting.bounds.insetBy(dx: -1, dy: -1).contains(panel))
            #expect(abs(panel.maxY - point.y) < 12 && panel.minX <= point.x + 12 && point.x <= panel.maxX + 12)
            if x == visible.minX + 40 {
                try s.key(0x1b, kVK_Escape)
            } else {
                try s.click(at: NSPoint(x: panel.minX - 20, y: panel.midY))
            }
            try await s.until { s.element(id) == nil }
        }
        #expect(state().0 == before.0 && state().1 == before.1)
        #expect(header.accessibilityPerformShowMenu())
        try await s.until { s.element(id) != nil }
        try s.key(0x1b, kVK_Escape)
        try await s.until { s.element(id) == nil }
        let cell = try #require(header.accessibilityChildren()?.first as? NSObject)
        cell.perform(NSSelectorFromString("accessibilityPerformAction:"), with: NSAccessibility.Action.showMenu.rawValue)
        try await s.until { s.element(id) != nil }
    }

    @Test func theMenuActionOpensItBesideASidebar() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer { s.close(); AX.enable(false) }
        try await s.until { s.hosting.testDescendants.contains { ($0 as? ColumnHeaderView)?.tableView?.accessibilityIdentifier() == "hosts-table" } }
        let header = try #require(s.hosting.testDescendants.lazy.compactMap { $0 as? ColumnHeaderView }
            .first { $0.tableView?.accessibilityIdentifier() == "hosts-table" })
        try await s.until { header.visibleRect.width > 200 }
        #expect(header.accessibilityPerformShowMenu())
        try await s.until { AX.find("overview-columns-panel", in: s.frame) != nil }
    }
}
