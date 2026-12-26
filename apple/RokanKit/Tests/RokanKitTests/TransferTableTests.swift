// Tests transfer table updates, actions and layout. Concurrent attempts can reach the mock in any order.
// Read existing cells after progress ticks because creating a cell could mask a missed reload.
// The table drops the speed history, which every running transfer gets after its first second, so expected rows do too.
// Use the coordinator for double-clicks since clickedRow needs a real event. See TransfersHostTests for
// live menu tracking.
import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private struct TableHost: View {
    let store: TransfersStore
    let list: TransferList
    let settings: SettingsStore
    let actions: TransferActions
    let width: CGFloat

    var body: some View {
        let record = TransferTable.record(list, store: store, settings: settings, status: actions.status)
        TransferTable(
            store: store, list: list, record: record, columns: record.columns(), theme: settings.theme, width: width, actions: actions
        )
    }
}

@MainActor private final class EventLog {
    var refreshed: [String] = []
}

@MainActor private struct Scene: HostedTable {
    let fixture: Fixture
    let stores: Stores
    let list: TransferList
    let place: FilesPlace
    let status: PickStatus
    let revealer: RecordingRevealer
    let pasteboard: RecordingPasteboard
    let log = EventLog()
    let hosting: NSView
    let frame: NSWindow

    static let local = FileManager.default.temporaryDirectory.appending(path: "rokan-transfer-table-tests").path

    static func make(_ list: TransferList = .page, height: CGFloat = 600) async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let status = PickStatus()
        let revealer = RecordingRevealer()
        let pasteboard = RecordingPasteboard()
        let actions = TransferActions(store: stores.transfers, status: status, revealer: revealer, pasteboard: pasteboard)
        let width: CGFloat = 1200
        let hosting = NSHostingView(
            rootView: TableHost(store: stores.transfers, list: list, settings: fixture.model.settings, actions: actions, width: width)
        )
        hosting.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        return Scene(
            fixture: fixture, stores: stores, list: list, place: place, status: status, revealer: revealer, pasteboard: pasteboard,
            hosting: hosting, frame: frame
        )
    }

    var store: TransfersStore { stores.transfers }
    var settings: SettingsStore { fixture.model.settings }

    var table: TransferTableView? {
        Self.descendants(of: hosting).lazy.compactMap { $0 as? TransferTableView }.first
    }

    var coordinator: TransferTable.Coordinator? {
        table?.delegate as? TransferTable.Coordinator
    }

    func displayed() -> [TransferRow] {
        guard let table, let coordinator else { return [] }
        return (0..<table.numberOfRows).compactMap { coordinator.transfer(at: $0) }
    }

    var expectedRows: [TransferRow] {
        store.rows(list).map {
            var row = $0
            (row.rates, row.average) = ([], "")
            return row
        }
    }

    func loaded() async throws -> (TransferTableView, TransferTable.Coordinator) {
        try await settled()
        let table = try #require(table)
        let coordinator = try #require(coordinator)
        coordinator.probe = { [log] event in
            if case .refreshed(let id) = event { log.refreshed.append(id) }
        }
        return (table, coordinator)
    }

    func upload(_ names: [String]) async throws {
        let paths = names.map { "\(Self.local)/\($0)" }
        for path in paths { #expect(fixture.app.mockLocal(path: path, size: 100)) }
        let count = Int(store.snapshot.total)
        #expect(await store.upload(at: place, local: paths).message == nil)
        #expect(Int(store.snapshot.total) == count + names.count)
    }

    func attempts(_ count: UInt32) async throws {
        try await until { fixture.app.mockTransfers() == count }
    }

    func id(_ name: String) throws -> String {
        try #require(store.allRows.first { $0.name == name }).id
    }

    func only(_ matches: (TransferRow) -> Bool) -> TransferRow? {
        let rows = store.allRows.filter(matches)
        return rows.count == 1 ? rows[0] : nil
    }

    func other(than id: String) throws -> String {
        try #require(only { $0.id != id }).id
    }

    func row(_ id: String) -> TransferRow? {
        store.row(id)
    }

    func displayRow(of id: String) -> Int? {
        guard let table, let coordinator else { return nil }
        return (0..<table.numberOfRows).first { coordinator.transfer(at: $0)?.id == id }
    }

    func column(_ id: String) -> NSTableColumn? {
        table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(id))
    }

    func cell<Cell: NSView>(_ column: String, _ id: String, as type: Cell.Type, make: Bool = true) -> Cell? {
        guard let table, let row = displayRow(of: id) else { return nil }
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0 else { return nil }
        return table.view(atColumn: index, row: row, makeIfNecessary: make) as? Cell
    }

    func select(_ id: String) throws {
        table?.selectRowIndexes([try #require(displayRow(of: id))], byExtendingSelection: false)
    }

    func scrollToMiddle() throws -> NSPoint {
        let table = try #require(table)
        let scroll = try #require(table.enclosingScrollView)
        let clip = scroll.contentView
        #expect(table.frame.height > clip.bounds.height)
        clip.scroll(to: NSPoint(x: 0, y: (table.frame.height - clip.bounds.height) / 2))
        scroll.reflectScrolledClipView(clip)
        #expect(clip.bounds.origin.y > 0)
        return clip.bounds.origin
    }

    var origin: NSPoint? {
        table?.enclosingScrollView?.contentView.bounds.origin
    }

    func key(_ characters: String, code: UInt16, command: Bool = false) {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: command ? [.command] : [], timestamp: 0, windowNumber: frame.windowNumber,
            context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
        )!
        table?.keyDown(with: event)
    }

    func returnKey() { key("\r", code: 36) }
    func commandDelete() { key(String(UnicodeScalar(NSDeleteCharacter)!), code: 51, command: true) }

    func rightClick(_ id: String) throws -> NSMenu? {
        let table = try #require(table)
        let rect = table.rect(ofRow: try #require(displayRow(of: id)))
        let event = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), modifierFlags: [],
                timestamp: 0, windowNumber: frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )
        )
        return table.contextItems(for: event)
    }

    func close() { fixture.close(frame) }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}

@MainActor @Suite(.serialized) struct TransferTableTests {
    @Test func pathsKeepTheLastTwoLevelsWhenTheyFit() {
        let path = "/home/mock/archive/build/42"
        #expect(TransferPathCell.abbreviated(path) { _ in true } == path)
        #expect(TransferPathCell.abbreviated(path) { $0.count <= 16 } == "/home/…/build/42")
        #expect(TransferPathCell.abbreviated(path) { $0.count <= 11 } == "/…/build/42")
        #expect(TransferPathCell.abbreviated("~/work/tree/build/42/") { $0.count <= 13 } == "~/…/build/42/")
        #expect(TransferPathCell.abbreviated("/Users/mock/Overview/") { $0.count <= 13 } == "/…/Overview/")
    }

    @Test func sectionsAreGroupRows() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(await s.store.setParallel(1).message == nil)
        try await s.upload(["a.txt", "b.txt", "c.txt"])
        try await s.attempts(1)
        let (table, coordinator) = try await s.loaded()
        #expect(table.accessibilityIdentifier() == "transfers-table")
        let sections = s.store.view(.page).sections
        #expect(sections.map(\.count) == [1, 2])
        #expect(table.numberOfRows == 5)
        for (row, section) in zip([0, 2], sections) {
            #expect(coordinator.tableView(table, isGroupRow: row))
            #expect(!coordinator.tableView(table, shouldSelectRow: row))
            let title = try #require(coordinator.tableView(table, viewFor: nil, row: row) as? TextCell)
            #expect(title.label.stringValue == "\(section.title) \(section.count)")
        }
        let all = IndexSet(integersIn: 0..<table.numberOfRows)
        #expect(coordinator.tableView(table, selectionIndexesForProposedSelection: all) == IndexSet([1, 3, 4]))

        s.store.toggle(.queued)
        try await s.until { table.numberOfRows == 3 }
        let queued = try #require(coordinator.tableView(table, viewFor: nil, row: 2) as? SectionCell)
        #expect(queued.toggle.accessibilityIdentifier() == "transfers-section-queued-toggle")
        queued.toggle.performClick(nil)
        try await s.until { table.numberOfRows == 5 }
        table.selectRowIndexes([1], byExtendingSelection: false)
        coordinator.collapseSelected()
        try await s.until { table.numberOfRows == 4 }
        #expect(s.store.collapsed == [.running])
        coordinator.expandAll()
        try await s.until { table.numberOfRows == 5 }
    }

    @Test func foldingKeepsTheTableSelectionAndScroll() async throws {
        let s = try await Scene.make(height: 300)
        defer { s.close() }
        #expect(await s.store.setParallel(4).message == nil)
        try await s.upload((0..<40).map { "f\($0).txt" })
        try await s.attempts(4)
        let (table, coordinator) = try await s.loaded()
        let sections = s.store.view(.page).sections
        #expect(sections.map(\.group) == [.running, .queued])
        let selected = try #require(s.store.rows(.page).last { $0.state == .queued }).id
        try s.select(selected)
        let (row, origin, reloads) = (table.selectedRow, try s.scrollToMiddle(), coordinator.reloads)
        s.store.toggle(.running)
        try await s.until { table.numberOfRows == Int(sections[1].count) + 2 }
        #expect(table.selectedRow == row - Int(sections[0].count) && s.store.selection == selected && s.origin == origin)
        s.store.toggle(.queued)
        try await s.until { table.numberOfRows == 2 }
        #expect(table.selectedRow == -1 && s.store.selection == selected)
        let clip = try #require(table.enclosingScrollView).contentView
        try await s.until { clip.constrainBoundsRect(clip.bounds) == clip.bounds }
        coordinator.expandAll()
        try await s.until { table.numberOfRows == 42 }
        #expect(table.selectedRow == row && s.store.selection == selected)
        #expect(s.displayed() == s.expectedRows)
        #expect(coordinator.reloads == reloads)
    }

    @Test func theProgressCellFollowsTheState() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(await s.store.setParallel(2).message == nil)
        try await s.upload(["a.txt", "b.txt"])
        try await s.attempts(2)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 68)))
        #expect(s.fixture.app.mockTransferStep(index: 1, step: .failed))
        try await s.until { s.only { $0.percent == 68 } != nil && s.only { $0.state == .failed } != nil }
        let (running, failed) = (try #require(s.only { $0.percent == 68 }).id, try #require(s.only { $0.state == .failed }).id)
        #expect(await s.store.setParallel(1).message == nil)
        try await s.upload(["c.txt"])
        let queued = try s.id("c.txt")
        #expect(s.row(queued)?.state == .queued)
        try await s.until { s.cell("progress", running, as: TransferProgressCell.self)?.content?.percent == 68 }
        try await s.settled()

        let bar = try #require(s.cell("progress", running, as: TransferProgressCell.self))
        #expect((bar.accessibilityValue() as? String)?.contains("68%") == true)
        let waiting = try #require(s.cell("progress", queued, as: TransferProgressCell.self)?.content)
        #expect(waiting.percent == nil)
        #expect(!waiting.status.isEmpty)
        #expect(waiting.status == s.row(queued)?.status)
        #expect(waiting.statusColor == .textSecondary)
        let failure = try #require(s.cell("progress", failed, as: TransferProgressCell.self)?.content)
        #expect(failure.percent == nil)
        #expect(failure.status == s.row(failed)?.status)
        #expect(failure.statusColor == .statusAlert)
    }

    @Test func theProgressColumnHoldsThePercentAndEtaAtItsDefaultASavedAndItsMinimumWidth() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(Fixture.showcase)
            defer { fixture.model.shutdown() }
            let settings = fixture.model.settings
            for density in [Density.compact, .standard] {
                try await settings.setDensity(density)
                for language in ["en", "zh-Hans"] {
                    try await settings.setLanguage(.tag(tag: language))
                    let theme = settings.theme
                    let columns = fixture.app.transfers().header().columns
                    #expect(columns.filter(\.defaultVisible).reduce(0) { $0 + $1.defaultWidth } == 880)
                    #expect(columns.allSatisfy { $0.defaultWidth.isMultiple(of: 8) })
                    for (id, sample) in [("size", "999.9 MB"), ("speed", "999.9 MB/s")] {
                        let width = try #require(columns.first { $0.id == id }?.defaultWidth)
                        let text = (sample as NSString).size(withAttributes: [.font: theme.font(.mono)]).width
                        #expect(text + 2 * theme.spacing(1) <= CGFloat(width) * CGFloat(theme.metrics.scale))
                    }
                    let column = try #require(columns.first { $0.id == "progress" })
                    let longest = [("duration-seconds", "s", "59"), ("remaining-minutes", "m", "59"), ("remaining-hours", "h", "999")]
                    for stored in [column.defaultWidth, 180, column.minWidth] {
                        let width = CGFloat(stored) * CGFloat(theme.metrics.scale)
                        for (id, key, n) in longest {
                            let eta = L("transfer-eta", ["time": L(id, [key: n])])
                            let content = TransferProgressCell.Content(percent: 100, eta: eta, status: "", statusColor: .textSecondary, note: "")
                            let layout = TransferProgressCell.layout(content, theme: theme, in: NSRect(x: 0, y: 0, width: width, height: 30))
                            let end = layout.last?.frame.maxX ?? .infinity
                            #expect(layout.map(\.text) == ["100%", "· " + eta])
                            #expect(end <= width, "\(density) \(language) \(eta): ends at \(end) of \(width) pt")
                        }
                    }
                }
            }
        }
    }

    @Test func actionButtonsFollowTheRow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(await s.store.setParallel(1).message == nil)
        try await s.upload(["a.txt", "b.txt"])
        try await s.attempts(1)
        _ = try await s.loaded()
        let (running, queued) = (try s.id("a.txt"), try s.id("b.txt"))
        let buttons = { (id: String) in s.cell("actions", id, as: TransferActionsCell.self)?.buttons ?? [] }
        #expect(buttons(running).map { $0.accessibilityIdentifier() } == ["transfer-pause-\(running)", "transfer-remove-\(running)"])
        #expect(
            buttons(queued).map { $0.accessibilityIdentifier() }
                == ["transfer-pause-\(queued)", "transfer-prioritize-\(queued)", "transfer-remove-\(queued)"]
        )
        let pause = try #require(buttons(running).first)
        #expect(pause.toolTip == nil)
        #expect(pause.accessibilityHelp() == L("ui-transfers-action-pause"))
        #expect(pause.accessibilityLabel() == L("ui-transfers-action-pause"))
        #expect(pause.frame.size == CGSize(width: CGFloat(s.settings.theme.metrics.h24), height: CGFloat(s.settings.theme.metrics.h24)))
        pause.performClick(nil)
        try await s.until { s.row(running)?.state == .paused }
        try await s.attempts(2)
        #expect(s.fixture.app.mockTransferStep(index: 1, step: .done))
        try await s.until { s.row(queued)?.state == .done }
        #expect(buttons(queued).isEmpty)
    }

    @Test func aPressRunsTheRowAndActionShownWhenItBegan() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(await s.store.setParallel(1).message == nil)
        try await s.upload(["a.txt", "b.txt", "c.txt"])
        try await s.attempts(1)
        _ = try await s.loaded()
        let (running, second, third) = (try s.id("a.txt"), try s.id("b.txt"), try s.id("c.txt"))
        let cell = try #require(s.cell("actions", third, as: TransferActionsCell.self))
        let (prioritize, other) = (cell.buttons[1], try #require(s.row(running)))
        #expect(prioritize.accessibilityIdentifier() == "transfer-prioritize-\(third)")
        prioritize.wantsLayer = true
        let motion = Motion(tokens: s.settings.theme.motion, policy: .focused, reduceMotion: false)
        cell.showControls(false)
        prioritize.layer?.add(try #require(motion.rowAction(show: false)), forKey: "rowAction")
        prioritize.press {
            cell.show(other, theme: s.settings.theme)
            #expect(prioritize.layer?.animation(forKey: "rowAction") == nil)
            #expect(prioritize.accessibilityIdentifier() == "transfer-remove-\(running)")
            prioritize.performClick(nil)
        }
        #expect(s.row(running) != nil)
        let ids = s.store.allRows.map(\.id)
        #expect(try #require(ids.firstIndex(of: third)) < (try #require(ids.firstIndex(of: second))))
    }

    @Test func aTickRedrawsOnlyChangedRows() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt", "b.txt", "c.txt"])
        try await s.attempts(3)
        let (_, coordinator) = try await s.loaded()
        #expect(s.store.allRows.allSatisfy { $0.state == .running })
        s.hosting.layoutSubtreeIfNeeded()
        var before: [String: (cell: TransferProgressCell, content: TransferProgressCell.Content?)] = [:]
        for row in s.store.allRows {
            let cell = try #require(s.cell("progress", row.id, as: TransferProgressCell.self))
            before[row.id] = (cell, cell.content)
        }
        let reloads = coordinator.reloads
        s.log.refreshed = []
        #expect(s.fixture.app.mockTransferStep(index: 1, step: .started(total: 100, offset: 40)))
        try await s.until { s.only { $0.percent == 40 } != nil }
        let second = try #require(s.only { $0.percent == 40 }).id
        #expect(before[second]?.content?.percent != 40)
        try await s.until { s.cell("progress", second, as: TransferProgressCell.self, make: false)?.content?.percent == 40 }
        for (id, drawn) in before where id != second {
            let cell = try #require(s.cell("progress", id, as: TransferProgressCell.self, make: false))
            #expect(cell === drawn.cell)
            #expect(cell.content == drawn.content)
        }
        #expect(!s.log.refreshed.isEmpty)
        #expect(Set(s.log.refreshed) == [second])
        #expect(coordinator.reloads == reloads)
    }

    @Test func aTickKeepsSelectionAndScroll() async throws {
        let s = try await Scene.make(height: 300)
        defer { s.close() }
        try await s.upload((0..<40).map { "f\($0).txt" })
        try await s.attempts(3)
        let (table, coordinator) = try await s.loaded()
        let selected = try s.id("f35.txt")
        try s.select(selected)
        #expect(s.store.selection == selected)
        let row = table.selectedRow
        let origin = try s.scrollToMiddle()
        let reloads = coordinator.reloads
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 50)))
        try await s.until { s.only { $0.percent == 50 } != nil }
        let first = try #require(s.only { $0.percent == 50 }).id
        try await s.until { s.cell("progress", first, as: TransferProgressCell.self)?.content?.percent == 50 }
        #expect(coordinator.reloads == reloads)
        #expect(table.selectedRow == row)
        #expect(s.store.selection == selected)
        #expect(s.origin == origin)
    }

    @Test func aRowThatChangesSectionKeepsItsSelection() async throws {
        let s = try await Scene.make(height: 300)
        defer { s.close() }
        #expect(await s.store.setParallel(1).message == nil)
        try await s.upload((0..<40).map { "f\($0).txt" })
        try await s.attempts(1)
        let (table, _) = try await s.loaded()
        let selected = try s.id("f0.txt")
        #expect(s.row(selected)?.state == .running)
        try s.select(selected)
        let origin = try s.scrollToMiddle()
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.until { s.row(selected)?.state == .done }
        try await s.attempts(2)
        try await s.settled()
        #expect(s.store.view(.page).sections.last?.group == .done)
        #expect(s.store.selection == selected)
        #expect(table.selectedRow == s.displayRow(of: selected))
        #expect(table.selectedRow == table.numberOfRows - 1)
        #expect(s.origin == origin)
    }

    @Test func aHiddenRowKeepsItsSelection() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt"])
        let other = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[1])
        #expect(await s.store.upload(at: other, local: ["\(Scene.local)/a.txt"]).message == nil)
        let (table, _) = try await s.loaded()
        let (hidden, shown) = (s.store.allRows[0], s.store.allRows[1])
        #expect(hidden.connection != shown.connection)
        try s.select(hidden.id)
        s.store.setFilter(TransferFilter(query: "", scope: .all, direction: nil, connection: shown.connection))
        try await s.until { s.displayRow(of: hidden.id) == nil && s.displayRow(of: shown.id) != nil }
        #expect(table.selectedRow == -1)
        #expect(s.store.selection == hidden.id)
        s.store.setFilter(TransferFilter(query: "", scope: .all, direction: nil, connection: nil))
        try await s.until { s.displayRow(of: hidden.id) != nil && table.selectedRow == s.displayRow(of: hidden.id) }
        #expect(s.store.selection == hidden.id)
    }

    @Test func returnPerformsTheFirstAction() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt", "b.txt"])
        try await s.attempts(2)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.until { s.only { $0.state == .done } != nil }
        let finished = try #require(s.only { $0.state == .done }).id
        let paused = try s.other(than: finished)
        s.store.pause(paused)
        _ = try await s.loaded()

        try s.select(finished)
        let before = s.store.snapshot
        s.returnKey()
        #expect(s.store.snapshot == before)
        #expect(s.revealer.revealed.isEmpty)
        #expect(s.pasteboard.copied.isEmpty)

        try s.select(paused)
        s.returnKey()
        try await s.until { s.row(paused).map { $0.state != .paused } == true }
    }

    @Test func returnDecidesFromTheDisplayedRow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt"])
        try await s.attempts(1)
        let id = try s.id("a.txt")
        s.store.pause(id)
        _ = try await s.loaded()
        try s.select(id)
        try await s.until { s.displayed().first?.state == .paused }
        s.store.resume(id)
        #expect(s.displayed().first?.state == .paused)
        #expect(s.row(id)?.actions.contains(.pause) == true)
        s.returnKey()
        #expect(s.row(id)?.state != .paused)
    }

    @Test func commandDeleteRemoves() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt", "b.txt"])
        _ = try await s.loaded()
        let id = try s.id("a.txt")
        try s.select(id)
        s.commandDelete()
        try await s.until { s.row(id) == nil && s.displayRow(of: id) == nil }
        #expect(s.store.selection == nil)
        #expect(s.row(try s.id("b.txt")) != nil)
    }

    @Test func doubleClickRevealsAFinishedDownload() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let rows = [try s.fixture.fileID(s.stores.files, named: "notes.txt"), try s.fixture.fileID(s.stores.files, named: "deploy.sh")]
        #expect(await s.store.download(at: s.place, rows: rows, to: Scene.local).message == nil)
        try await s.attempts(2)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.until { s.only { $0.state == .done } != nil }
        let finished = try #require(s.only { $0.state == .done }).id
        let running = try s.other(than: finished)
        let (table, coordinator) = try await s.loaded()
        #expect(table.doubleAction == #selector(TransferTable.Coordinator.doubleClick(_:)))
        coordinator.doubleClicked(row: try #require(s.displayRow(of: running)))
        #expect(s.revealer.revealed.isEmpty)
        coordinator.doubleClicked(row: try #require(s.displayRow(of: finished)))
        #expect(s.revealer.revealed == [s.store.localPath(finished)])
        #expect(s.revealer.revealed.first?.isEmpty == false)
    }

    @Test func theMenuListsTheRowActions() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt", "b.txt"])
        try await s.attempts(2)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .failed))
        try await s.until { s.only { $0.state == .failed } != nil }
        let failed = try #require(s.only { $0.state == .failed }).id
        _ = try await s.loaded()
        try s.select(try s.other(than: failed))
        let menu = try #require(try s.rightClick(failed))
        #expect(s.store.selection == failed)
        #expect(!menu.autoenablesItems)
        #expect(menu.items.map { $0.identifier?.rawValue } == ["transfers-menu-retry", "transfers-menu-remove", "transfers-menu-copy-path"])
        #expect(
            menu.items.map(\.title)
                == [L("ui-transfers-action-retry"), L("ui-transfers-action-remove"), L("ui-transfers-action-copy-path")]
        )
        menu.performActionForItem(at: 2)
        #expect(s.pasteboard.copied == [s.store.remotePath(failed)])
        #expect(s.pasteboard.copied.first?.isEmpty == false)
    }

    @Test func headerClicksCycleTheSort() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.upload(["a.txt"])
        let (table, coordinator) = try await s.loaded()
        let name = try #require(s.column("name"))
        coordinator.tableView(table, didClick: name)
        try await s.until { s.store.view(.page).sort == SortState(column: "name", ascending: true) && table.indicatorImage(in: name) != nil }
        coordinator.tableView(table, didClick: name)
        try await s.until { s.store.view(.page).sort == SortState(column: "name", ascending: false) }
        coordinator.tableView(table, didClick: name)
        try await s.until { s.store.view(.page).sort == nil && table.indicatorImage(in: name) == nil }
        #expect(table.tableColumns.allSatisfy { table.indicatorImage(in: $0) == nil })
        #expect(s.status.error == nil)
    }

    @Test func thePanelKeepsItsOwnColumnsAndSort() async throws {
        let s = try await Scene.make(.panel)
        defer { s.close() }
        try await s.upload(["a.txt"])
        let (table, coordinator) = try await s.loaded()
        #expect(table.accessibilityIdentifier() == "transfers-panel-table")
        #expect(coordinator.record.table == "transfers-panel")
        let page = s.settings.table("transfers")
        coordinator.tableView(table, didClick: try #require(s.column("size")))
        try await s.until { s.store.view(.panel).sort == SortState(column: "size", ascending: true) }
        #expect(s.store.view(.page).sort == nil)

        let scale = CGFloat(s.settings.theme.metrics.scale)
        try #require(s.column("from")).width = 200 * scale
        coordinator.headerChanged()
        try await s.until { s.settings.tables["transfers-panel"]?.columns.first { $0.id == "from" }?.width == 200 }
        #expect(s.settings.table("transfers") == page)
        #expect(s.status.error == nil)
    }
}
