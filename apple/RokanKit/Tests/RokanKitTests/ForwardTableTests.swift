// Tests the forwards table and terminal panel under live traffic and stale selections.
// Inspect the bound actions here. ForwardsHostTests exercises the dropdown overlay under traffic.
// Cells have layers only in a window on screen. There, NSButton.performClick runs a nested event loop that can end the
// test process with a success status, so call the action instead.
import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private final class EventLog {
    var events: [ForwardTable.Coordinator.Event] = []

    var sent: [ForwardTable.Coordinator.Sent] {
        events.compactMap { if case .sent(let sent) = $0 { sent } else { nil } }
    }

    func confirmed(_ id: String) -> Bool? {
        events.lazy.compactMap { if case .confirmed(id, let proceeds) = $0 { proceeds } else { nil } }.first
    }
}

@MainActor private struct Scene: HostedScene {
    let fixture: Fixture
    let stores: Stores
    let window: WindowState
    let confirmer: AnsweringConfirmer
    let pasteboard: RecordingPasteboard
    let clock: ManualClock
    let opener: RecordingOpener
    let log = EventLog()
    let hosting: NSView
    let frame: NSWindow

    static func make(height: CGFloat = 600, panel: Bool = false) async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { !stores.forwards.snapshot.loading }
        let window = WindowState()
        let confirmer = AnsweringConfirmer(true)
        let pasteboard = RecordingPasteboard()
        let clock = ManualClock()
        let opener = RecordingOpener()
        let page = (panel ? AnyView(ForwardsPanel()) : AnyView(ForwardsPage()))
            .environment(fixture.model.settings).environment(window).environment(fixture.model).environment(stores.forwards)
            .environment(\.confirmer, confirmer).environment(\.pasteboard, pasteboard).environment(\.clock, clock)
            .environment(\.urlOpener, opener)
        let hosting = NSHostingView(rootView: page)
        let frame = hosting.testWindow(width: 1400, height: height)
        return Scene(
            fixture: fixture, stores: stores, window: window, confirmer: confirmer, pasteboard: pasteboard, clock: clock,
            opener: opener, hosting: hosting, frame: frame
        )
    }

    var forwards: ForwardsStore { stores.forwards }
    var settings: SettingsStore { fixture.model.settings }

    var table: ForwardTableView? {
        hosting.testDescendants.lazy.compactMap { $0 as? ForwardTableView }.first
    }

    static func loaded(height: CGFloat = 600) async throws -> (Scene, ForwardTableView, ForwardTable.Coordinator) {
        let s = try await make(height: height)
        do {
            let snapshot = { s.forwards.snapshot }
            try await s.until { s.table?.numberOfRows == snapshot().rows.count + snapshot().sections.count }
            let table = try #require(s.table)
            let coordinator = try #require(table.delegate as? ForwardTable.Coordinator)
            coordinator.probe = { [log = s.log] in log.events.append($0) }
            return (s, table, coordinator)
        } catch {
            s.close()
            throw error
        }
    }

    func row(_ id: String) -> ForwardRow? { forwards.snapshot.rows.first { $0.id == id } }

    func displayRow(of id: String) -> Int? {
        guard let table, let coordinator = table.delegate as? ForwardTable.Coordinator else { return nil }
        return (0..<table.numberOfRows).first { coordinator.forward(at: $0)?.id == id }
    }

    func displayed() -> [String] {
        guard let table, let coordinator = table.delegate as? ForwardTable.Coordinator else { return [] }
        return (0..<table.numberOfRows).compactMap { coordinator.forward(at: $0)?.id }
    }

    func column(_ id: String) -> NSTableColumn? {
        table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(id))
    }

    func cell<Cell: NSView>(_ column: String, _ id: String, as type: Cell.Type) -> Cell? {
        guard let table, let row = displayRow(of: id) else { return nil }
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0 else { return nil }
        return table.view(atColumn: index, row: row, makeIfNecessary: true) as? Cell
    }

    func select(_ id: String) throws {
        table?.selectRowIndexes([try #require(displayRow(of: id))], byExtendingSelection: false)
    }

    func run(_ id: String) async throws {
        #expect(await forwards.start(id).message == nil)
        try await until { row(id)?.state == .running }
    }

    func key(_ characters: String, code: UInt16) {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: frame.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
        )!
        table?.keyDown(with: event)
    }

    func space() { key(" ", code: 49) }
    func enter() { key("\r", code: 36) }
    func delete() { key(String(UnicodeScalar(NSDeleteCharacter)!), code: 51) }

    func close() { fixture.close(frame) }
}

@MainActor private func picks(_ menu: NSMenu) -> [ForwardActions.MenuPick] {
    menu.items.compactMap { $0.representedObject as? ForwardActions.MenuPick }
}

@MainActor @Suite(.serialized) struct ForwardTableTests {
    private let ids = Fixture.Showcase.forwards

    @Test func rowsAndSectionsMatchTheSnapshot() async throws {
        let (s, table, coordinator) = try await Scene.loaded()
        defer { s.close() }
        let snapshot = s.forwards.snapshot
        #expect(table.accessibilityIdentifier() == "forwards-table")
        let first = try #require(snapshot.rows.first)
        let index = try #require(s.displayRow(of: first.id))
        let actions = try #require(s.cell("actions", first.id, as: ForwardActionsCell.self))
        let rowView = try #require(table.rowView(atRow: index, makeIfNecessary: true))
        #expect(actions.alphaValue == 0)
        rowView.mouseEntered(with: NSEvent())
        #expect(actions.alphaValue == 1)
        rowView.mouseExited(with: NSEvent())
        #expect(actions.alphaValue == 0)
        #expect(s.displayed() == snapshot.rows.map(\.id))
        for (index, section) in snapshot.sections.enumerated() {
            let row = Int(section.start) + index
            #expect(coordinator.tableView(table, isGroupRow: row) && !coordinator.tableView(table, shouldSelectRow: row))
            let title = try #require(coordinator.tableView(table, viewFor: nil, row: row) as? TextCell)
            #expect(title.label.stringValue == section.title)
            #expect(title.label.accessibilityIdentifier() == "forwards-section-\(section.group ?? "ungrouped")")
        }
        for row in snapshot.rows {
            #expect(s.cell("name", row.id, as: TextCell.self)?.label.accessibilityIdentifier() == "forward-\(row.id)")
            #expect(s.cell("name", row.id, as: TextCell.self)?.label.stringValue == row.title)
            #expect(s.cell("listen", row.id, as: TextCell.self)?.label.stringValue == row.listen)
            #expect(s.cell("target", row.id, as: TextCell.self)?.label.stringValue == row.target)
            let host = try #require(s.cell("host", row.id, as: ForwardHostCell.self))
            #expect(host.label.stringValue == row.host)
            #expect(host.label.accessibilityValue() == row.host + " · " + L("ui-forwards-disconnected"))
            #expect(s.cell("status", row.id, as: ForwardStatusCell.self)?.label.stringValue == row.status)
            let tag = switch row.kind {
            case .local: L("ui-forward-kind-local")
            case .remote: L("ui-forward-kind-remote")
            case .dynamic: L("ui-forward-kind-dynamic")
            }
            #expect(s.cell("kind", row.id, as: ForwardKindCell.self)?.accessibilityLabel() == tag)
            let actions = try #require(s.cell("actions", row.id, as: ForwardActionsCell.self))
            #expect(actions.copy.accessibilityIdentifier() == "forward-copy-\(row.id)")
            #expect(actions.edit.accessibilityIdentifier() == "forward-edit-\(row.id)")
            #expect(actions.open.isHidden == (row.kind != .local))
        }
        let all = IndexSet(integersIn: 0..<table.numberOfRows)
        #expect(coordinator.tableView(table, selectionIndexesForProposedSelection: all).count == snapshot.rows.count)
        let section = try #require(snapshot.sections.first)
        let hidden = snapshot.rows[Int(section.start)..<Int(section.start + section.count)].map(\.id)
        let title = try #require(coordinator.tableView(table, viewFor: nil, row: 0) as? SectionCell)
        #expect(title.toggle.accessibilityIdentifier() == "forwards-section-\(section.group ?? "ungrouped")-toggle")
        title.toggle.performClick(nil)
        try await s.until { table.numberOfRows == snapshot.rows.count + snapshot.sections.count - hidden.count }
        #expect(s.displayed() == snapshot.rows.map(\.id).filter { !hidden.contains($0) })
        let collapsed = try #require(coordinator.tableView(table, viewFor: nil, row: 0) as? SectionCell)
        #expect(collapsed.toggle.accessibilityLabel() == L("ui-group-expand"))
        collapsed.toggle.performClick(nil)
        try await s.until { s.displayed() == snapshot.rows.map(\.id) }
        var row = first
        row.state = .failed
        row.status = "Could not start because the requested port is in use."
        row.detail = row.status
        let cell = ForwardStatusCell()
        cell.show(row, theme: s.fixture.model.settings.theme)
        #expect(cell.label.stringValue == row.status && cell.label.accessibilityHelp() == row.detail)
    }

    @Test(arguments: [false, true]) func foldingMovesOnlyTheRowsOfTheGroup(reduced: Bool) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let forwards = s.stores.forwards
        try await s.until { !forwards.snapshot.loading }
        s.show(ForwardsPage().environment(\._accessibilityReduceMotion, reduced))
        let snapshot = forwards.snapshot
        let (section, last) = (try #require(snapshot.sections.first), try #require(snapshot.rows.last))
        let (count, total) = (Int(section.count), snapshot.rows.count + snapshot.sections.count)
        var table: ForwardTableView? { s.hosting.testDescendants.lazy.compactMap { $0 as? ForwardTableView }.first }
        try await s.until { table?.numberOfRows == total && table?.view(atColumn: 0, row: 0, makeIfNecessary: false)?.layer != nil }
        let list = try #require(table)
        let coordinator = try #require(list.delegate as? ForwardTable.Coordinator)
        list.selectRowIndexes([total - 1], byExtendingSelection: false)
        list.scrollRowToVisible(0)
        let clip = try #require(list.enclosingScrollView).contentView
        let (origin, reloads) = (clip.bounds.origin, coordinator.reloads)
        let header = try #require(list.view(atColumn: 0, row: 0, makeIfNecessary: false) as? SectionCell)
        let below = try #require(list.view(atColumn: 0, row: count + 1, makeIfNecessary: false))
        func animates(_ key: String, _ view: NSView?) -> Bool {
            ([view] + (view?.testDescendants ?? [])).contains { $0?.layer?.animation(forKey: key) != nil }
        }
        for open in [false, true, false, true] {
            let rows = total - (open ? 0 : count)
            header.onToggle?()
            try await s.until { list.numberOfRows == rows }
            #expect(animates("turn", header) == !reduced)
            #expect(animates("expand", list.rowView(atRow: 1, makeIfNecessary: false)) == (open && !reduced))
            #expect(list.selectedRow == rows - 1 && forwards.selection == last.id && clip.bounds.origin == origin)
            #expect(header.toggle.accessibilityLabel() == L(open ? "ui-group-collapse" : "ui-group-expand"))
        }
        #expect(coordinator.reloads == reloads)
        try await s.until { !animates("turn", header) && !animates("expand", list) }
        #expect(list.view(atColumn: 0, row: count + 1, makeIfNecessary: false) === below)
        #expect((0..<total).compactMap { coordinator.forward(at: $0)?.id } == snapshot.rows.map(\.id))
        list.selectRowIndexes([1], byExtendingSelection: false)
        header.onToggle?()
        try await s.until { forwards.selection == nil && list.selectedRow == -1 }
    }

    @Test func draftingDoesNotCommitTableRows() async throws {
        let (s, _, coordinator) = try await Scene.loaded()
        defer { s.close() }
        let id = try #require(s.forwards.snapshot.rows.first?.id)
        s.forwards.beginEdit(id, origin: .editor)
        var input = try #require(s.forwards.editing?.input)
        for _ in 0..<12 {
            input.name += "a"
            s.forwards.update(input)
            coordinator.update(coordinator.parent)
        }
        #expect(!s.log.events.contains(.committed))
        s.forwards.select(id, in: .page)
        coordinator.update(coordinator.parent)
        #expect(s.log.events.filter { $0 == .committed }.count == 1)
    }

    @Test func aForwardWithoutANameShowsItsListenAddress() async throws {
        let (s, _, _) = try await Scene.loaded()
        defer { s.close() }
        s.forwards.beginEdit(ids[0], origin: .page)
        var input = try #require(s.forwards.editing?.input)
        input.name = ""
        s.forwards.update(input)
        #expect(await s.forwards.saveEdit(try #require(s.forwards.editing)).message == nil)
        let row = try #require(s.row(ids[0]))
        try await s.until { s.cell("name", row.id, as: TextCell.self)?.label.stringValue == row.listen }
    }

    @Test func hostCellFollowsTheSshSession() async throws {
        let (s, _, _) = try await Scene.loaded()
        defer { s.close() }
        let row = try #require(s.row(ids[0]))
        func spoken() -> String? { s.cell("host", row.id, as: ForwardHostCell.self)?.label.accessibilityValue() }
        let session = s.stores.sessions.connect(connection: row.connection)
        try await s.until { spoken() == row.host + " · " + L("ui-host-status-connected") }
        s.stores.sessions.closeSession(session: session)
        try await s.until { spoken() == row.host + " · " + L("ui-forwards-disconnected") }
    }

    @Test func toggleCellStartsAndStops() async throws {
        let (s, _, _) = try await Scene.loaded()
        defer { s.close() }
        let id = ids[0]
        func toggle() throws -> ForwardToggleCell { try #require(s.cell("toggle", id, as: ForwardToggleCell.self)) }
        for on in [false, true] {
            try #require(try toggle().hosting).rootView.toggle(on)
            try toggle().toggle()
            try await s.until { s.row(id)?.state == (on ? .stopped : .running) && (try? toggle().on) == !on }
        }

        let prompts = s.stores.prompts
        s.fixture.app.mockPromptNext(prompt: .password)
        try toggle().toggle()
        try await s.until {
            s.row(id)?.state == .starting && !prompts.snapshot.pending.isEmpty
                && s.forwards.pendingSwitches[id] == true
                && s.cell("toggle", id, as: ForwardToggleCell.self)?.spinning == true
        }
        #expect(s.cell("toggle", id, as: ForwardToggleCell.self)?.on == true)
        try toggle().toggle()
        try await s.until {
            s.row(id)?.state == .stopped && prompts.snapshot.pending.isEmpty
                && s.forwards.pendingSwitches[id] == nil
                && s.cell("toggle", id, as: ForwardToggleCell.self)?.spinning == false
        }
    }

    @Test func sortingAndColumnChangesStayInTheForwardsTable() async throws {
        let (s, table, coordinator) = try await Scene.loaded()
        defer { s.close() }
        let listen = try #require(s.column("listen"))
        for ascending in [true, false] {
            let before = s.displayed()
            coordinator.tableView(table, didClick: listen)
            try await s.until {
                s.forwards.snapshot.sort == SortState(column: "listen", ascending: ascending) && s.displayed() == s.forwards.snapshot.rows.map(\.id)
            }
            #expect(s.displayed() != before, "Sort ascending = \(ascending)")
            if ascending { #expect(table.indicatorImage(in: listen) != nil) }
        }
        coordinator.tableView(table, didClick: try #require(s.column("actions")))
        #expect(s.forwards.snapshot.sort == SortState(column: "listen", ascending: false))
        #expect(s.window.forwardsStatus.error == nil, "Sorting the listen column")

        let hosts = s.settings.table("hosts")
        let record = coordinator.record
        #expect(record.table == "forwards")
        await record.setVisible("host", false)
        let stored = try #require(s.settings.tables["forwards"]?.columns.first { $0.id == "host" })
        #expect(!stored.visible && stored.userSet)
        try await s.until { s.column("host")?.isHidden == true }

        let scale = CGFloat(s.settings.theme.metrics.scale)
        listen.width = 200 * scale
        coordinator.headerChanged()
        try await s.until { s.settings.tables["forwards"]?.columns.first { $0.id == "listen" }?.width == 200 }
        #expect(s.settings.table("hosts") == hosts && s.window.forwardsStatus.error == nil, "Changing column visibility and width")
    }

    @Test func trafficUpdatesPreserveSelectionScrollAndMenuTarget() async throws {
        let (s, table, coordinator) = try await Scene.loaded(height: 420)
        defer { s.close() }
        let (running, other) = (ids[3], ids[7])
        try await s.run(running)
        let scroll = try #require(table.enclosingScrollView)
        let clip = scroll.contentView
        #expect(table.frame.height > clip.bounds.height)
        try s.select(other)
        #expect(s.forwards.selection == other)
        clip.scroll(to: NSPoint(x: 0, y: (table.frame.height - clip.bounds.height) / 2))
        scroll.reflectScrolledClipView(clip)
        let origin = clip.bounds.origin
        #expect(origin.y > 0)
        let selected = table.selectedRow

        let menu = try #require(table.actionSource)
        let rect = table.rect(ofRow: try #require(s.displayRow(of: running)))
        let point = table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
        let event = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: point, modifierFlags: [], timestamp: 0, windowNumber: s.frame.windowNumber,
                context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )
        )
        #expect(table.contextItems(for: event) === menu)
        let clicked = table.clickedRow
        #expect(clicked == s.displayRow(of: running))
        coordinator.menuNeedsUpdate(menu)
        let items = menu.items
        #expect(!items.isEmpty && picks(menu).map(\.id) == Array(repeating: running, count: items.count))

        #expect(s.fixture.app.mockForwardStep(forward: running, step: .traffic(open: 2, total: 7, sent: 4096, received: 8192)))
        try await s.fixture.waitUntil(seconds: 5) { s.row(running)?.open == 2 }
        try await s.until {
            s.cell("status", running, as: ForwardStatusCell.self)?.label.stringValue == s.row(running)?.status
        }
        #expect(s.forwards.selection == other && table.selectedRow == selected)
        #expect(clip.bounds.origin == origin)
        #expect(table.clickedRow == clicked)
        #expect(picks(menu).map(\.id) == Array(repeating: running, count: items.count))
    }

    @Test func selectionFollowsTheSnapshot() async throws {
        let (s, table, _) = try await Scene.loaded()
        defer { s.close() }
        let cleared = { (id: String, leave: @MainActor () async throws -> Void) in
            try s.select(id)
            #expect(s.forwards.selection == id)
            try await leave()
            try await s.until { s.forwards.selection == nil && table.selectedRow == -1 }
            s.space()
            s.enter()
            s.delete()
            table.copy(nil)
            #expect(s.log.sent.isEmpty && s.confirmer.asked.isEmpty)
            #expect(s.pasteboard.copied.isEmpty && s.forwards.editing == nil)
        }
        try await cleared(ids[0]) { s.forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: .remote, connection: nil)) }
        s.forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: nil, connection: nil))
        try await s.until { s.displayRow(of: ids[0]) != nil }
        try await cleared(ids[3]) { #expect(await s.forwards.delete(ids[3]).message == nil) }
        try await cleared(ids[7]) { #expect(await s.stores.hosts.delete(ids: [Fixture.Showcase.hosts[7]], keep: []).message == nil) }
        #expect(s.row(ids[7]) == nil)
    }

    @Test func theTerminalPanelListsEveryForwardWhateverThePageFilter() async throws {
        let s = try await Scene.make(panel: true)
        defer { s.close() }
        s.forwards.setFilter(ForwardFilter(query: "", scope: .failed, kind: nil, connection: nil))
        let snapshot = { s.forwards.snapshot }
        try await s.until { s.displayed() == snapshot().allRows.map(\.id) && snapshot().rows.count < snapshot().allRows.count }
        #expect(s.table?.numberOfRows == snapshot().allRows.count + snapshot().allSections.count)
        let hidden = try #require(snapshot().allRows.first { row in !snapshot().rows.contains { $0.id == row.id } })
        try s.select(hidden.id)
        s.enter()
        #expect(s.forwards.editing?.id == hidden.id)
    }

    @Test(arguments: [false, true]) func staleMenuStartIsDropped(filtered: Bool) async throws {
        let (s, table, coordinator) = try await Scene.loaded()
        defer { s.close() }
        let menu = try #require(table.actionSource)
        let start = { try #require(menu.items.firstIndex { ($0.representedObject as? ForwardActions.MenuPick)?.action == .start }) }

        try s.select(ids[0])
        coordinator.menuNeedsUpdate(menu)
        menu.performActionForItem(at: try start())
        #expect(s.log.sent == [.action(.start, ids[0])])
        if filtered {
            s.forwards.setFilter(ForwardFilter(query: "", scope: .running, kind: nil, connection: nil))
            #expect(s.row(ids[0]) == nil)
            #expect(await s.forwards.start(ids[3]).message == nil)
            try await s.until { s.row(ids[3])?.state == .running }
            s.forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: nil, connection: nil))
            #expect(s.row(ids[0])?.state == .stopped && s.forwards.snapshot.running == 1)
            return
        }
        try await s.until { s.row(ids[0])?.state == .running }
        s.log.events = []
        try s.select(ids[1])
        coordinator.menuNeedsUpdate(menu)
        #expect(picks(menu).map(\.id).allSatisfy { $0 == ids[1] })
        #expect(await s.forwards.delete(ids[1]).message == nil)
        menu.performActionForItem(at: try start())
        #expect(s.log.sent.isEmpty && s.forwards.snapshot.running == 1)

        try s.select(ids[3])
        coordinator.menuNeedsUpdate(menu)
        #expect(menu.items[try start()].isEnabled)
        try await s.run(ids[3])
        menu.performActionForItem(at: try start())
        #expect(s.log.sent.isEmpty && s.row(ids[3])?.state == .running)
    }

    @Test func menuAndRowActionsFollowForwardState() async throws {
        let (s, table, coordinator) = try await Scene.loaded()
        defer { s.close() }
        let menu = try #require(table.actionSource)
        let check = { (id: String) in
            try s.select(id)
            coordinator.menuNeedsUpdate(menu)
            let expected = s.forwards.menu(id)
            #expect(!expected.isEmpty)
            for filled in [menu, coordinator.menu(for: id)] {
                #expect(picks(filled).map(\.action) == expected.map(\.action))
                #expect(filled.items.map(\.isEnabled) == expected.map(\.enabled))
            }
        }
        try check(ids[0])
        try await s.run(ids[6])
        try check(ids[6])
        try await s.run(ids[3])
        #expect(s.fixture.app.mockForwardStep(forward: ids[3], step: .gaveUp))
        try await s.until { s.row(ids[3])?.state == .failed }
        try check(ids[3])
        try check(ids[2])
        #expect(try #require(s.cell("actions", ids[2], as: ForwardActionsCell.self)).copy.isEnabled == false)
        await s.forwards.stop(ids[3])
        try await s.until { s.row(ids[3])?.state == .stopped }

        let id = ids[0]
        let url = try #require(s.forwards.url(id))
        try await s.run(id)
        try await s.until { s.cell("actions", id, as: ForwardActionsCell.self)?.open.isEnabled == true }
        for opens in [true, false] {
            s.opener.result = opens
            try #require(s.cell("actions", id, as: ForwardActionsCell.self)).open.performClick(nil)
            #expect(s.opener.opened.map(\.absoluteString) == (opens ? [url] : [url, url]), "Open the running forward using the displayed URL")
            #expect(s.window.forwardsStatus.error == (opens ? nil : L("ui-forward-open-failed")))
        }
        let address = s.forwards.address(id)
        #expect(!address.isEmpty)
        s.pasteboard.report = { [toasts = s.window.toasts] in toasts.copied($0) }
        try #require(s.cell("actions", id, as: ForwardActionsCell.self)).copy.performClick(nil)
        #expect(s.pasteboard.copied == [address])
        try await s.until { s.cell("actions", id, as: ForwardActionsCell.self)?.copied == true && s.clock.waiting == 1 }
        s.clock.advance(by: .milliseconds(1200))
        try await s.until { s.cell("actions", id, as: ForwardActionsCell.self)?.copied == false }

        try s.select(ids[3])
        table.copy(nil)
        #expect(s.pasteboard.copied == [address, s.forwards.address(ids[3])])
        #expect(s.window.forwardCopied.id == nil)

        try s.select(ids[2])
        #expect(try #require(s.cell("actions", ids[2], as: ForwardActionsCell.self)).copy.isEnabled == false)
        table.copy(nil)
        #expect(s.pasteboard.copied.count == 2, "An unavailable address must not replace the copied value")
        try #require(s.cell("actions", ids[0], as: ForwardActionsCell.self)).edit.performClick(nil)
        #expect(s.forwards.editing?.id == ids[0] && s.forwards.editing?.origin == .page)
        s.forwards.cancelEdit()
        try s.select(ids[3])
        s.enter()
        #expect(s.forwards.editing?.id == ids[3])
    }

    @Test(arguments: [false, true]) func deleteRequiresConfirmationAndCurrentRow(stale: Bool) async throws {
        let (s, _, _) = try await Scene.loaded()
        defer { s.close() }
        let id = ids[1]
        let name = try #require(s.row(id)).name
        try s.select(id)
        if stale {
            s.confirmer.hold()
            s.delete()
            try await s.until { s.confirmer.asked.count == 1 }
            s.forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: .remote, connection: nil))
            #expect(s.row(id) == nil)
            s.confirmer.release()
            try await s.until { s.log.confirmed(id) != nil }
            #expect(s.log.confirmed(id) == false)
            #expect(s.forwards.rows(for: Fixture.Showcase.hosts[0]).contains { $0.id == id })
            #expect(s.window.forwardsStatus.error == nil)
            return
        }
        s.confirmer.answer = false
        s.delete()
        #expect(s.log.sent == [.action(.delete, id)])
        try await s.until { s.log.confirmed(id) != nil }
        #expect(s.log.confirmed(id) == false && s.confirmer.asked.map(\.identifier) == ["forward-delete"])
        #expect(s.confirmer.asked.last?.message == name && s.row(id) != nil)
        s.log.events = []
        s.confirmer.answer = true
        s.delete()
        try await s.until { s.row(id) == nil && s.displayRow(of: id) == nil }
        #expect(s.log.confirmed(id) == true && s.confirmer.asked.count == 2)
        #expect(s.window.forwardsStatus.error == nil)
    }
}
