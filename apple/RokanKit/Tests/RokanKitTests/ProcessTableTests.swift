// Tests process table layout, selection, incremental updates and row actions.
// Send selection-clearing clicks directly because the table handles them before native tracking.
// Stop at menu construction in the package process. ProcessesHostTests exercises live tracking.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private struct TableHost: View {
    let store: ProcessesStore
    let settings: SettingsStore
    let actions: ProcessActions
    let owner: String
    let width: CGFloat

    var body: some View {
        let record = ProcessTable.record(store: store, settings: settings, status: actions.window.processesStatus)
        ProcessTable(
            store: store, record: record, columns: record.columns(), theme: settings.theme, width: width, actions: actions,
            owner: owner
        )
    }
}

@MainActor private final class EventLog {
    var refreshed: [String] = []
}

@MainActor private struct Scene: HostedTable {
    let fixture: Fixture
    let rig: ProcessesRig
    let window: WindowState
    let confirmer: AnsweringConfirmer
    let log = EventLog()
    let hosting: NSView
    let frame: NSWindow

    static func make(width: CGFloat = 1200, height: CGFloat = 600, rows: [ProcessRow] = ["a", "b", "c"].map { processRow($0) })
        async throws -> Scene
    {
        let fixture = try await Fixture.make(Fixture.populated)
        let width = width * CGFloat(fixture.model.settings.theme.metrics.scale)
        let rig = ProcessesRig()
        rig.store.claim(rig.owner, connection: "c")
        rig.show(listing("c", .live, rows))
        let window = WindowState()
        let confirmer = AnsweringConfirmer(true)
        let actions = ProcessActions(store: rig.store, window: window, confirmer: confirmer)
        let hosting = NSHostingView(
            rootView: TableHost(store: rig.store, settings: fixture.model.settings, actions: actions, owner: rig.owner, width: width)
        )
        hosting.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        let scene = Scene(fixture: fixture, rig: rig, window: window, confirmer: confirmer, hosting: hosting, frame: frame)
        try await scene.settled()
        return scene
    }

    var store: ProcessesStore { rig.store }
    var settings: SettingsStore { fixture.model.settings }

    var table: ProcessTableView? {
        Self.descendants(of: hosting).lazy.compactMap { $0 as? ProcessTableView }.first
    }

    var coordinator: ProcessTable.Coordinator? {
        table?.delegate as? ProcessTable.Coordinator
    }

    func displayed() -> [String] {
        guard let table, let coordinator else { return [] }
        return (0..<table.numberOfRows).compactMap { coordinator.row(at: $0)?.id }
    }

    var expectedRows: [String] { store.allRows.map(\.id) }

    func loaded() async throws -> (ProcessTableView, ProcessTable.Coordinator) {
        try await settled()
        let table = try #require(table)
        let coordinator = try #require(coordinator)
        coordinator.probe = { [log] event in
            if case .refreshed(let id) = event { log.refreshed.append(id) }
        }
        return (table, coordinator)
    }

    func shown() -> [String] {
        table?.tableColumns.filter { !$0.isHidden }.map(\.identifier.rawValue) ?? []
    }

    func column(_ id: String) -> NSTableColumn? {
        table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(id))
    }

    func displayRow(of id: String) -> Int? {
        displayed().firstIndex(of: id)
    }

    func cell(_ column: String, _ id: String, make: Bool = true) -> TextCell? {
        guard let table, let row = displayRow(of: id) else { return nil }
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0 else { return nil }
        return table.view(atColumn: index, row: row, makeIfNecessary: make) as? TextCell
    }

    func select(_ id: String) throws {
        table?.selectRowIndexes([try #require(displayRow(of: id))], byExtendingSelection: false)
    }

    var origin: NSPoint? {
        table?.enclosingScrollView?.contentView.bounds.origin
    }

    func mouse(_ type: NSEvent.EventType, at point: NSPoint, _ flags: NSEvent.ModifierFlags = []) throws -> NSEvent {
        let table = try #require(table)
        return try #require(
            NSEvent.mouseEvent(
                with: type, location: table.convert(point, to: nil), modifierFlags: flags, timestamp: 0,
                windowNumber: frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )
        )
    }

    func center(of id: String) throws -> NSPoint {
        let rect = try #require(table).rect(ofRow: try #require(displayRow(of: id)))
        return NSPoint(x: rect.midX, y: rect.midY)
    }

    var blank: NSPoint {
        let bounds = table?.bounds ?? .zero
        return NSPoint(x: bounds.midX, y: bounds.maxY - 2)
    }

    func rightClick(at point: NSPoint) throws -> NSMenu? {
        try #require(table).contextItems(for: try mouse(.rightMouseDown, at: point))
    }

    func key(_ characters: String, code: UInt16) {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: frame.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
        )!
        table?.keyDown(with: event)
    }

    func close() { fixture.close(frame) }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}

@MainActor @Suite(.serialized) struct ProcessTableTests {
    @Test(arguments: [
        (280, ["name", "cpu"]), (160, ["name"]),
        (processColumns.filter(\.defaultVisible).reduce(0) { $0 + CGFloat($1.defaultWidth) } - 1, ["name", "pid", "user", "cpu", "memory"]),
    ] as [(CGFloat, [String])])
    func aDockWidthShowsColumnsByPriority(width: CGFloat, shown: [String]) async throws {
        let s = try await Scene.make(width: width)
        defer { s.close() }
        if width == 280 {
            #expect(s.table?.accessibilityIdentifier() == "processes-table")
        }
        try await s.until { s.shown() == shown }
    }

    @Test func columnsTheUserTurnedOnStayAndTheTableScrollsSideways() async throws {
        let s = try await Scene.make(width: 280)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        for id in ["command", "threads", "state"] { await coordinator.record.setVisible(id, true) }
        try await s.until { s.shown() == ["name", "threads", "state", "command"] }
        let scroll = try #require(table.enclosingScrollView)
        #expect(scroll.hasHorizontalScroller)
        try await s.until { table.frame.width > scroll.contentView.bounds.width }
        #expect(s.column("command")?.width == 120 * CGFloat(s.settings.theme.metrics.scale))
    }

    @Test func numbersAreRightAlignedWithTabularDigits() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        await (try #require(s.coordinator)).record.setVisible("threads", true)
        try await s.until { s.shown().contains("threads") }
        let theme = s.settings.theme
        for id in ["pid", "cpu", "memory", "threads"] {
            let cell = try #require(s.cell(id, "b"))
            #expect(cell.label.alignment == .right)
            #expect(cell.label.font == .monospacedDigitSystemFont(ofSize: CGFloat(theme.metrics.body), weight: .regular))
        }
        for id in ["name", "user"] {
            let cell = try #require(s.cell(id, "b"))
            #expect(cell.label.alignment == .natural)
            #expect(cell.label.font == theme.font(.body))
        }
    }

    @Test func anEmptyCPUDrawsADash() async throws {
        let s = try await Scene.make(rows: [processRow("a", cpu: ""), processRow("b", cpu: "12.5%")])
        defer { s.close() }
        #expect(s.cell("cpu", "a")?.label.stringValue == "\u{2014}")
        #expect(s.cell("cpu", "b")?.label.stringValue == "12.5%")
    }

    @Test func theCommandCellIsOneLineWithItsFullTextAsTooltip() async throws {
        let command = "/srv/app/bin/app-web --port 8080 --workers 4 " + String(repeating: "--flag ", count: 30)
        let s = try await Scene.make(rows: [processRow("a", command: command), processRow("b")])
        defer { s.close() }
        let cell = try #require(s.cell("command", "a"))
        #expect(cell.label.stringValue == command)
        #expect(cell.label.lineBreakMode == .byTruncatingTail)
        #expect(cell.label.cell?.wraps == false)
        #expect(cell.label.frame.height < 2 * (cell.label.font?.boundingRectForFont.height ?? 0))
        #expect(cell.label.accessibilityHelp() == command)
        #expect(s.cell("command", "b")?.label.accessibilityHelp() == nil)
        #expect(s.cell("name", "a")?.accessibilityHelp() == nil)
    }

    @Test func aTickReloadsChangedRowsInPlace() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (_, coordinator) = try await s.loaded()
        let reloads = coordinator.reloads
        var next = listing("c", .live, [processRow("a"), processRow("b", cpu: "4.0%"), processRow("c")], revision: 2)
        next.header.orderVersion = 1
        s.rig.show(next)
        try await s.until { s.cell("cpu", "b", make: false)?.label.stringValue == "4.0%" }
        #expect(s.log.refreshed == ["b"])
        #expect(coordinator.reloads == reloads)
    }

    @Test func aReorderReloadsKeepsTheSelectionAndDoesNotScroll() async throws {
        let ids = (0..<60).map { "r\($0)" }
        let s = try await Scene.make(height: 300, rows: ids.map { processRow($0) })
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        try s.select("r40")
        #expect(s.store.selection == "r40")
        let clip = try #require(table.enclosingScrollView).contentView
        clip.scroll(to: NSPoint(x: 0, y: (table.frame.height - clip.bounds.height) / 2))
        let origin = try #require(s.origin)
        #expect(origin.y > 0)
        let reloads = coordinator.reloads
        s.rig.show(
            listing("c", .live, ids.reversed().map { processRow($0) }, revision: 2, sort: SortState(column: "name", ascending: false))
        )
        try await s.until { s.displayed() == ids.reversed() }
        #expect(coordinator.reloads == reloads + 1)
        #expect(s.store.selection == "r40")
        #expect(table.selectedRow == s.displayRow(of: "r40"))
        #expect(s.origin == origin)
    }

    @Test func aHeaderClickSorts() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        coordinator.tableView(table, didClick: try #require(s.column("name")))
        try await s.until { s.rig.stub.calls.contains("setSort name true") }
        s.rig.show(listing("c", .live, s.store.allRows, revision: 2, sort: SortState(column: "name", ascending: true)))
        try await s.until { s.column("name").map { table.indicatorImage(in: $0) != nil } == true }
        coordinator.tableView(table, didClick: try #require(s.column("name")))
        try await s.until { s.rig.stub.calls.contains("setSort name false") }
        coordinator.tableView(table, didClick: try #require(s.column("command")))
        #expect(s.rig.stub.count("setSort") == 2)
        #expect(s.window.processesStatus.error == nil)
    }

    @Test func aHeaderResizeAndReorderAreWritten() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        try #require(s.column("user")).width = 150 * CGFloat(s.settings.theme.metrics.scale)
        table.moveColumn(2, toColumn: 1)
        coordinator.headerChanged()
        try await s.until {
            let stored = s.settings.tables["processes"]?.columns
            return stored?.prefix(3).map(\.id) == ["name", "user", "pid"] && stored?.first { $0.id == "user" }?.width == 152
        }
        #expect(s.window.processesStatus.error == nil)
    }

    @Test func aLanguageChangeRetitlesTheHeader() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        var columns = processColumns
        columns[0].title = "Nom"
        s.rig.show(listing("c", .live, s.store.allRows, columns: columns))
        try await s.until { s.column("name")?.title == "Nom" }
    }

    @Test(arguments: ["escape", "blank click", "command click"])
    func aGestureClearsTheSelection(gesture: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (table, _) = try await s.loaded()
        try s.select("b")
        switch gesture {
        case "escape":
            #expect(s.store.selection == "b")
            s.key("\u{1b}", code: 53)
        case "blank click":
            #expect(table.row(at: s.blank) == -1)
            table.mouseDown(with: try s.mouse(.leftMouseDown, at: s.blank))
        default:
            table.mouseDown(with: try s.mouse(.leftMouseDown, at: try s.center(of: "b"), .command))
        }
        #expect(s.store.selection == nil)
        try await s.until { table.selectedRow == -1 }
    }

    @Test func theMenuIsRustsMenuForTheClickedRow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (table, _) = try await s.loaded()
        s.rig.stub.script { $0.menu = [.end, .kill] }
        let menu = try #require(try s.rightClick(at: try s.center(of: "b")))
        #expect(menu.items.map(\.title) == [L("ui-processes-end"), L("ui-processes-kill")])
        #expect(s.rig.stub.calls.contains("menu b"))
        #expect(s.store.selection == "b")
        #expect(table.selectedRow == s.displayRow(of: "b"))
        #expect(table.clickedRow == s.displayRow(of: "b"))
    }

    @Test func aBlankClickHasNoMenu() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.loaded()
        s.rig.stub.script { $0.menu = [.end, .kill] }
        #expect(try s.rightClick(at: s.blank) == nil)
        #expect(s.store.selection == nil)
    }

    @Test func aRowWithoutActionsHasNoMenu() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.loaded()
        #expect(try s.rightClick(at: try s.center(of: "b")) == nil)
        #expect(s.rig.stub.calls.contains("menu b"))
    }

    @Test func aMenuItemActsOnTheRowItOpenedOn() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.loaded()
        s.rig.stub.script {
            $0.menu = [.end, .kill]
            $0.confirmation = ProcessConfirmation(title: "End?", message: "PID")
        }
        let menu = try #require(try s.rightClick(at: try s.center(of: "b")))
        s.store.selection = nil
        s.rig.show(listing("c", .live, ["c", "a", "b"].map { processRow($0) }, revision: 2))
        try await s.settled()
        try s.select("a")
        #expect(s.store.selection == "a")
        menu.performActionForItem(at: 1)
        try await s.rig.until { s.rig.stub.count("signal") == 1 }
        #expect(s.rig.stub.calls.filter { $0.hasPrefix("signal") } == ["signal b kill"])
        #expect(s.confirmer.asked.map(\.identifier) == ["processes-kill"])
    }
}
