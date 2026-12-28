// Tests overview table layout, revision changes and live updates. HostTableHostTests drives real gestures.
// Measure toolbar overflow after loading because the empty-state import label is longer.
// Drain queued coordinator work before checking refreshed rows. Initial CPU samples can exceed the default fixture timeout.
import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

final class RecordingHosts: HostsProtocol, @unchecked Sendable {
    private let base: any HostsProtocol
    private let lock = NSLock()
    private var recorded: [UInt32] = []
    private var groupRecorded: [[UInt32]] = []
    private var batchRecorded: [Bool] = []
    private var created = 0
    private var incomplete: String?
    private var held = false
    private var shifted = false
    private var advancing = false
    private var advanced = false
    private let gate: AsyncStream<Void>
    private let release: AsyncStream<Void>.Continuation

    init(_ base: any HostsProtocol) {
        self.base = base
        (gate, release) = AsyncStream<Void>.makeStream()
    }

    func commandTargets() -> [BatchTarget] { base.commandTargets() }

    var limits: [UInt32] {
        lock.withLock { recorded }
    }

    var groupPages: [[UInt32]] {
        lock.withLock { groupRecorded }
    }

    var creates: Int { lock.withLock { created } }
    func holdCreate() { lock.withLock { held = true } }
    func shiftNextPage() { lock.withLock { shifted = true } }
    func advanceAtNextPage() { lock.withLock { advancing = true } }
    func open() { release.yield() }

    func selectHost(id: String?) { base.selectHost(id: id) }
    func desktopRows() -> [HostRow] { base.desktopRows() }
    var batches: [Bool] { lock.withLock { batchRecorded } }
    func setBatch(window: String, on: Bool) {
        lock.withLock { batchRecorded.append(on) }
        base.setBatch(window: window, on: on)
    }
    func toggleDesktops() { base.toggleDesktops() }
    func toggleSection(group: String?) { base.toggleSection(group: group) }
    func leaveIncomplete(_ id: String) { lock.withLock { incomplete = id } }
    func requiresEdit(id: String) -> Bool { lock.withLock { incomplete == id } || base.requiresEdit(id: id) }
    func row(id: String) -> HostRow? { base.row(id: id) }
    func rows(offset: UInt32, limit: UInt32) -> RowsPage {
        let shift = lock.withLock {
            recorded.append(limit)
            advanced = advanced || advancing
            defer { shifted = false }
            return shifted || advanced
        }
        let page = base.rows(offset: offset, limit: limit)
        return shift ? RowsPage(revision: page.revision &+ 1, rows: page.rows) : page
    }

    func address(id: String) -> String { base.address(id: id) }
    func canDisconnect(id: String) -> Bool { base.canDisconnect(id: id) }
    func createGroup(parent: String?, name: String) async throws -> String {
        let hold = lock.withLock {
            created += 1
            defer { held = false }
            return held
        }
        if hold { for await _ in gate { break } }
        return try await base.createGroup(parent: parent, name: name)
    }
    func delete(ids: [String], keep: [String]) async throws { try await base.delete(ids: ids, keep: keep) }
    func deleteGroup(id: String) async throws { try await base.deleteGroup(id: id) }
    func groupHosts(group: String?, offset: UInt32, limit: UInt32) -> GroupHostsPage {
        let shift = lock.withLock {
            groupRecorded.append([offset, limit])
            defer { shifted = false }
            return shifted
        }
        let page = base.groupHosts(group: group, offset: offset, limit: limit)
        return shift ? GroupHostsPage(revision: page.revision &+ 1, hosts: page.hosts) : page
    }
    func menu(ids: [String]) -> [MenuItem] { base.menu(ids: ids) }
    func moveToGroup(ids: [String], group: String?, approval: MoveApproval?) async throws {
        try await base.moveToGroup(ids: ids, group: group, approval: approval)
    }
    func reload() async throws { try await base.reload() }
    func renameGroup(id: String, name: String) async throws { try await base.renameGroup(id: id, name: name) }
    func setFavorite(ids: [String], favorite: Bool) async throws { try await base.setFavorite(ids: ids, favorite: favorite) }
    func setGrouped(grouped: Bool) async throws { try await base.setGrouped(grouped: grouped) }
    func setQuery(query: String) { base.setQuery(query: query) }
    func setScope(scope: Scope) { base.setScope(scope: scope) }
    func setStatusFilter(filter: HostStatusFilter) { base.setStatusFilter(filter: filter) }
    func setSort(column: String, ascending: Bool) async throws { try await base.setSort(column: column, ascending: ascending) }
    func setTags(id: String, tags: [String]) async throws { try await base.setTags(id: id, tags: tags) }
    func state() -> HostsSnapshot {
        var snapshot = base.state()
        if lock.withLock({ advanced }) { snapshot.revision &+= 1 }
        return snapshot
    }
}

@MainActor @Observable private final class Mount {
    var on = true
}

private struct Mounted<Content: View>: View {
    let mount: Mount
    let content: Content

    var body: some View {
        if mount.on { content }
    }
}

@MainActor private struct TableScene: HostedScene {
    let fixture: Fixture
    let stores: Stores
    let hosts: HostsStore
    let recorder: RecordingHosts?
    let window: WindowState
    let confirmer: AnsweringConfirmer
    let pasteboard: RecordingPasteboard
    let monitor: MonitorRig
    let mount: Mount
    let hosting: NSView
    let frame: NSWindow

    static func make(
        _ scenario: MockScenario, width: CGFloat = 1200, recording: Bool = false, record: [ColumnState]? = nil
    ) async throws -> TableScene {
        let (fixture, stores) = try await Fixture.stores(scenario)
        let width = width * CGFloat(fixture.model.settings.theme.metrics.scale)
        if let record { try await fixture.model.settings.setColumns(table: "hosts", columns: record).get() }
        let recorder = recording ? RecordingHosts(fixture.app.hosts()) : nil
        let hosts = recorder.map { HostsStore(hosts: $0, sessions: stores.sessions, bridge: fixture.bridge, app: fixture.model) } ?? stores.hosts
        let window = WindowState()
        let confirmer = AnsweringConfirmer(true)
        let pasteboard = RecordingPasteboard()
        let monitor = MonitorRig()
        let page = OverviewPage()
            .environment(fixture.model.settings).environment(window).environment(fixture.model)
            .environment(stores.sessions).environment(hosts).environment(stores.editor).environment(stores.importer)
            .environment(stores.keys).environment(stores.prompts)
            .environment(monitor.store).environment(\.confirmer, confirmer).environment(\.pasteboard, pasteboard)
        let mount = Mount()
        let hosting = NSHostingView(rootView: Mounted(mount: mount, content: page))
        hosting.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: 1000), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        return TableScene(
            fixture: fixture, stores: stores, hosts: hosts, recorder: recorder, window: window, confirmer: confirmer,
            pasteboard: pasteboard, monitor: monitor, mount: mount, hosting: hosting, frame: frame
        )
    }

    var settings: SettingsStore { fixture.model.settings }

    var stored: [ColumnState]? {
        SettingsStore(model: fixture.app.settings(), bridge: fixture.bridge).table("hosts")?.columns
    }

    var actions: HostActions {
        HostActions(
            model: fixture.model, pins: fixture.model.pins, hosts: hosts, editor: stores.editor, keys: stores.keys, settings: settings,
            window: window, status: window.overviewStatus,
            confirmer: confirmer, pasteboard: pasteboard
        )
    }

    var table: HostTableView? {
        Self.descendants(of: hosting).lazy.compactMap { $0 as? HostTableView }.first
    }

    func loaded(total: UInt32 = Fixture.Showcase.total) async throws -> (HostTableView, HostTable.Coordinator) {
        try await until { hosts.snapshot.total == total && table?.numberOfRows == hosts.displayCount }
        await drain()
        let table = try #require(table)
        return (table, try #require(table.delegate as? HostTable.Coordinator))
    }

    func drain() async {
        await withCheckedContinuation { continuation in
            RunLoop.main.perform { continuation.resume() }
        }
        hosting.layoutSubtreeIfNeeded()
    }

    func displayRow(of id: String) -> Int? {
        guard let table, let coordinator = table.delegate as? HostTable.Coordinator else { return nil }
        return (0..<table.numberOfRows).first { coordinator.host(at: $0)?.id == id }
    }

    func column(_ id: String) -> NSTableColumn? {
        table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier(id))
    }

    func cell<Cell: NSView>(_ host: String, _ column: String, as: Cell.Type = Cell.self) -> Cell? {
        guard let table, let row = displayRow(of: host) else { return nil }
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0 else { return nil }
        return table.view(atColumn: index, row: row, makeIfNecessary: false) as? Cell
    }

    func usage(_ hosts: [HostUsage]) {
        monitor.stub.script { $0.state.hosts = hosts }
        monitor.notify()
    }

    func close() { fixture.close(frame) }

    static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}

@MainActor @Suite(.serialized) struct HostTableTests {
    private let hostIDs = Fixture.Showcase.hosts

    @Test func sectionHeadersToggleWithoutBeingSelectable() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        let snapshot = s.hosts.snapshot
        try #require(snapshot.sections.count > 1)
        #expect(coordinator.numberOfRows(in: table) == Int(snapshot.shown) + snapshot.sections.count)
        #expect(table.accessibilityIdentifier() == "hosts-table")
        let section = snapshot.sections[0]
        #expect(!coordinator.tableView(table, shouldSelectRow: 0))
        let title = try #require(coordinator.tableView(table, viewFor: nil, row: 0) as? SectionCell)
        #expect(title.label.stringValue == "\(section.title)  \(section.count)")
        #expect(title.label.accessibilityIdentifier() == "hosts-section-\(section.group ?? "ungrouped")")
        let host = try #require(coordinator.host(at: 1))
        #expect(coordinator.tableView(table, shouldSelectRow: 1))
        #expect((coordinator.tableView(table, viewFor: s.column("name"), row: 1) as? TextCell)?.label.accessibilityIdentifier() == "host-\(host.id)")
        let all = IndexSet(integersIn: 0..<table.numberOfRows)
        #expect(coordinator.tableView(table, selectionIndexesForProposedSelection: all).count == Int(snapshot.shown))

        let rows = table.numberOfRows
        #expect(title.toggle.accessibilityLabel() == L("ui-group-collapse"))
        title.toggle.performClick(nil)
        try await s.until { table.numberOfRows == rows - Int(section.count) }
        #expect(coordinator.tableView(table, isGroupRow: 1))
        #expect(coordinator.host(at: 2)?.id == s.hosts.row(at: Int(snapshot.sections[1].start))?.id)
        let collapsed = try #require(coordinator.tableView(table, viewFor: nil, row: 0) as? SectionCell)
        #expect(collapsed.toggle.accessibilityLabel() == L("ui-group-expand"))
        collapsed.toggle.performClick(nil)
        try await s.until { table.numberOfRows == rows }
        #expect(coordinator.host(at: 1)?.id == host.id)
    }

    @Test func filterPillsToggleTheStatusFilter() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, _) = try await s.loaded()
        s.stores.sessions.connect(connection: hostIDs[0])
        try await s.until { s.hosts.snapshot.connected == 1 }
        let snapshot = s.hosts.snapshot
        let actions = s.actions
        actions.toggle(.connected)
        try await s.until { s.hosts.snapshot.shown == 1 && table.numberOfRows == s.hosts.displayCount }
        actions.toggle(.disconnected)
        #expect(s.hosts.snapshot.statusFilter == .disconnected && s.hosts.snapshot.shown == snapshot.total - 1)
        actions.toggle(.disconnected)
        #expect(s.hosts.snapshot.statusFilter == .all && s.hosts.snapshot.shown == snapshot.total)
    }

    @Test func rowActionsRunTheHostActions() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let (table, _) = try await s.loaded()
        let (connected, idle) = (hostIDs[0], hostIDs[1])
        func buttons(_ host: String) -> [String] {
            s.cell(host, "actions", as: ActionsCell.self)?.buttons.map { $0.accessibilityIdentifier() } ?? []
        }
        func button(_ host: String, _ action: HostRowAction) throws -> NSButton {
            try #require(s.cell(host, "actions", as: ActionsCell.self)?.buttons.first { $0.accessibilityIdentifier() == "host-\(action.rawValue)-\(host)" })
        }
        #expect(buttons(idle) == ["host-connect-\(idle)", "host-more-\(idle)"])
        #expect(try button(idle, .connect).accessibilityLabel() == L("ui-host-action-connect"))
        s.stores.sessions.connect(connection: connected)
        try await s.until {
            s.stores.sessions.snapshot.sessions.first?.status == .connected
                && buttons(connected) == ["terminal", "files", "more"].map { "host-\($0)-\(connected)" }
        }
        #expect(try button(connected, .files).isHidden)
        #expect(try !button(idle, .connect).isHidden)
        let selected = try #require(s.displayRow(of: connected))
        table.selectRowIndexes([selected], byExtendingSelection: false)
        try await s.until { s.cell(connected, "actions", as: ActionsCell.self)?.buttons.first?.isHidden == false }
        #expect(try button(connected, .more).accessibilityLabel() == L("ui-more"))
        #expect(try button(connected, .files).accessibilityHelp() == L("ui-panel-files"))
        s.fixture.model.page = .overview
        try button(connected, .terminal).performClick(nil)
        try await s.until { s.fixture.model.page == .terminal }
        #expect(s.stores.sessions.snapshot.sessions.count == 1)
        s.fixture.model.page = .overview
        try button(connected, .files).performClick(nil)
        try await s.until { s.fixture.model.page == .terminal && s.settings.layout(page: "terminal").map { [$0.leading, $0.bottom, $0.trailing].contains { $0.active == "files" } } == true }
        #expect(s.stores.sessions.snapshot.sessions.count == 1)
        s.fixture.model.page = .overview
        try button(idle, .connect).performClick(nil)
        try await s.until { s.stores.sessions.snapshot.sessions.count == 2 && s.fixture.model.page == .terminal }
    }

    @Test func hostActionsReflectConnectionAndBatchState() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        _ = try await s.loaded()
        var host = try #require(s.hosts.row(at: 0))
        let row = OverviewRowView()
        let cell = ActionsCell()
        row.addSubview(cell)
        row.isSelected = true
        row.hovering = true
        row.checked = false
        #expect(!row.filled)
        row.checked = true
        #expect(row.filled)
        host.status = .connected(sessions: 1)
        cell.show(host, theme: s.settings.theme, batch: true)
        #expect(cell.buttons.isEmpty)
        for status in [HostStatus.idle, .failed(session: "a")] {
            host.status = status
            cell.show(host, theme: s.settings.theme, batch: true)
            #expect(cell.buttons.count == 1 && !cell.buttons[0].isHidden)
        }
        row.theme = s.settings.theme
        host.status = .idle
        for when in ["4 hours ago", ""] {
            host.lastUsed = when
            row.host = host
            row.show(usage: nil)
            #expect(row.merged.stringValue == (when.isEmpty ? L("ui-host-never") : L("ui-host-last-connected", ["when": when])))
        }
        let states: [(HostStatus, HostRowAction)] = [
            (.connecting(session: "a"), .cancel), (.reconnecting(session: "a", attempt: 2, inSecs: 4), .stop),
            (.loginFailed(reason: "denied"), .edit), (.hostKey(session: "a", changed: true), .fingerprint), (.failed(session: "a"), .retry),
            (.background(reason: nil, terminal: false), .cancel), (.background(reason: nil, terminal: true), .connect),
            (.background(reason: "problem", terminal: false), .retry), (.background(reason: "problem", terminal: true), .connect),
        ]
        for (status, action) in states {
            host.status = status
            host.statusText = "problem"
            row.host = host
            row.show(usage: usage(host.id, cpu: 100, cpuText: "10%"))
            #expect(!row.merged.isHidden)
            #expect(row.merged.stringValue == host.statusText)
            #expect((row.merged.textColor == s.settings.theme.nsColor(.textAlert)) == (DotStyle.host(status) == .filled(.statusAlert)))
            cell.show(host, theme: s.settings.theme)
            let shown = action == .connect ? [action, .more] : [action]
            #expect(cell.buttons.compactMap(\.shown?.action) == shown && cell.buttons[0].accessibilityIdentifier() == "host-\(action.rawValue)-\(host.id)")
        }
    }

    @Test func connectingAnIncompleteDesktopOpensTheEditor() async throws {
        let s = try await TableScene.make(Fixture.showcase, recording: true)
        defer { s.close() }
        _ = try await s.loaded()
        let host = try #require(s.hosts.row(at: 0))
        s.recorder?.leaveIncomplete(host.id)
        await s.actions.act(.connect, on: host, monitor: s.stores.monitor)
        #expect(s.window.sheet == .editor && s.fixture.app.mockCalls(call: MockCall.startPin) == 0)
    }

    @Test func hostSpinnerFollowsAppMotionSetting() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        _ = try await s.loaded()
        try await s.settings.setReduceMotion(.off)
        let clock = SpinnerClock.shared
        let baseline = clock.subscribers
        try #require(s.fixture.app.mockHold(call: MockCall.openSshTerminal))
        defer { _ = s.fixture.app.mockRelease(call: MockCall.openSshTerminal) }
        let id = hostIDs[0]
        s.stores.sessions.connect(connection: id)
        try await s.until { s.cell(id, "name", as: NameCell.self)?.spinner != nil && clock.subscribers > baseline }
        try await s.settings.setReduceMotion(.on)
        try await s.until { clock.subscribers == baseline }
        #expect(s.cell(id, "name", as: NameCell.self)?.spinner != nil)
    }

    @Test func systemVersionKeepsTheFullReleaseName() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 896)
        defer { s.close() }
        let id = hostIDs[0]
        var reading = usage(id)
        reading.osLogo = "debian"
        reading.osVersion = "12"
        reading.osShortText = "Debian 12"
        reading.osText = "Debian GNU/Linux 12 (bookworm)"
        reading.osHint = reading.osText
        s.usage([reading])
        _ = try await s.loaded()
        try await s.until { s.cell(id, "os", as: TextCell.self)?.label.stringValue == "12" }
        let cell = try #require(s.cell(id, "os", as: TextCell.self))
        #expect(cell.accessibilityHelp() == reading.osText)
        #expect(cell.label.spoken == reading.osText)
        reading.osLogo = nil
        s.usage([reading])
        try await s.until { cell.label.stringValue == "Debian 12" }
    }

    @Test func queryCommitsWithoutViewUpdate() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        _ = try await s.loaded()
        let window = WindowState()
        let actions = HostActions(
            model: s.fixture.model, pins: s.fixture.model.pins, hosts: s.hosts, editor: s.stores.editor, keys: s.stores.keys, settings: s.settings,
            window: window, status: window.overviewStatus, confirmer: s.confirmer, pasteboard: s.pasteboard
        )
        let view = HostTable(
            actions: actions, monitor: s.monitor.store, snapshot: s.hosts.snapshot,
            columns: HostColumns.merge(s.hosts.snapshot.columns, []), theme: s.settings.theme, width: 1200
        )
        let coordinator = view.makeCoordinator()
        let scroll = coordinator.make()
        coordinator.update(view)
        var commits: [UInt64] = []
        window.hostTable.onCommit = { commits.append($0) }
        s.hosts.setQuery("db")
        let revision = s.hosts.snapshot.revision
        try await s.fixture.waitUntil { commits == [revision] }
        let table = try #require(scroll.documentView as? NSTableView)
        #expect(table.numberOfRows == s.hosts.displayCount)
    }

    @Test func sortByHeader() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        #expect(s.hosts.snapshot.sort == SortState(column: "name", ascending: true))
        let name = try #require(s.column("name"))
        coordinator.tableView(table, didClick: name)
        try await s.until { s.hosts.snapshot.sort == SortState(column: "name", ascending: false) }
        #expect(table.indicatorImage(in: name) != nil)
        let tags = try #require(s.column("tags"))
        coordinator.tableView(table, didClick: tags)
        try await Task.sleep(for: .milliseconds(100))
        #expect(s.hosts.snapshot.sort == SortState(column: "name", ascending: false))
        #expect(s.window.overviewStatus.error == nil)
        #expect(table.indicatorImage(in: tags) == nil)
    }

    @Test func hostColumnsKeepActionsLastAfterMovingAndFitting() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        let last = table.numberOfColumns - 1
        #expect(!coordinator.tableView(table, shouldReorderColumn: last, toColumn: 0))
        #expect(!coordinator.tableView(table, shouldReorderColumn: 0, toColumn: last))
        await s.actions.record.moveColumn("os", by: -2)
        try await s.until { table.tableColumns.first?.identifier.rawValue == "os" }
        await s.actions.record.setVisible("kernel", true)
        try await s.until { s.column("kernel")?.isHidden == false }
        #expect(table.tableColumns.last?.identifier.rawValue == "actions")
        s.actions.fitColumns()
        try await s.until { s.stored?.contains { $0.width != nil } == true }
        #expect(s.stored?.last?.id == "actions")
    }

    @Test(arguments: ["host", "load"]) func columnVisibilityPersistsAndResets(column: String) async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let actions = s.actions
        if column == "load" { await actions.record.setVisible(column, true) }
        let (table, _) = try await s.loaded()
        try await s.hosts.setSort(column: "port", ascending: false).get()
        await actions.setGrouped(false)
        try await s.until { s.column(column)?.isHidden == false && table.numberOfRows == Int(s.hosts.snapshot.shown) }
        await actions.record.setVisible(column, false)
        try await s.until { s.column(column)?.isHidden == true }
        let fresh = try #require(SettingsStore(model: s.fixture.app.settings(), bridge: s.fixture.bridge).table("hosts"))
        let hidden = try #require(fresh.columns.first { $0.id == column })
        #expect(!hidden.visible && hidden.userSet)
        #expect(fresh.sort == SortState(column: "port", ascending: false))
        #expect(!fresh.grouped)
        await actions.record.reset()
        #expect(s.settings.tables["hosts"]?.columns == [])
        #expect(actions.columns().allSatisfy { $0.visible == $0.def.defaultVisible && !$0.userSet })
        try await s.until { s.column("host")?.isHidden == false }
    }

    @Test func shellCollapsesDetailThenSidebarThenAddressAndRestoresInReverse() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let table = try #require(table(in: s))
        let coordinator = try #require(table.delegate as? HostTable.Coordinator)
        let row = try #require((0..<table.numberOfRows).first { coordinator.host(at: $0) != nil })
        table.selectRowIndexes([row], byExtendingSelection: false)
        let host = try #require(s.stores.hosts.selected?.id)
        let stages: [(CGFloat, Set<Dock>)] = [(1440, []), (1280, [.trailing]), (1024, [.leading, .trailing]), (895, [.leading, .trailing])]
        try await s.until { s.window.liveDocks["overview"]?.contains(.trailing) == true }
        for (width, auto) in stages + stages.reversed().dropFirst() {
            s.resize(width)
            try await s.until {
                s.window.dockAuto["overview"] == auto && (s.field("sidebar-filter") == nil) == auto.contains(.leading)
                    && table.tableColumn(withIdentifier: .init("host"))?.isHidden == (width == 895)
            }
            #expect(s.stores.hosts.selected?.id == host)
        }
        s.resize(1280)
        try await s.until { s.window.dockAuto["overview"] == [.trailing] }
        await s.window.toggleDock(.trailing, page: .overview, settings: s.settings)
        try await s.until { s.window.dockAuto["overview"] == [.leading] }
        await s.window.toggleDock(.leading, page: .overview, settings: s.settings)
        try await s.until { s.window.dockAuto["overview"] == [.trailing] }
        #expect(s.settings.layout(page: "overview") == nil)
    }

    @Test(arguments: [false, true]) func headerEditsSurviveUsageRefreshAndStoreUnscaledWidths(afterUpdate: Bool) async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        try await s.settings.setUiScale(150)
        let scale = CGFloat(s.settings.theme.metrics.scale)
        let host = try #require(s.column("host"))
        let initial = try #require(s.actions.columns().first { $0.id == "host" }).points(scale)
        try await s.until { abs(host.width - initial) < 0.5 }
        if afterUpdate {
            let revision = s.fixture.app.mockTouchHosts(count: Fixture.Showcase.total)
            s.hosts.refresh()
            try await s.until { s.hosts.snapshot.revision == revision }
        }
        host.width = 240 * scale
        table.moveColumn(2, toColumn: 1)
        let order = table.tableColumns.map(\.identifier.rawValue)
        s.usage([usage(hostIDs[0], cpu: 240, cpuText: "24%")])
        await s.drain()
        #expect(table.tableColumns.map(\.identifier.rawValue) == order)
        #expect(abs(host.width - 240 * scale) < 0.5)
        coordinator.headerChanged()
        try await s.until { s.stored?.map(\.id) == order && s.stored?.first { $0.id == "host" }?.width == 240 }
    }

    @Test func doubleClickOpens() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (_, coordinator) = try await s.loaded()
        coordinator.open(row: try #require(s.displayRow(of: hostIDs[0])))
        try await s.until { s.stores.sessions.snapshot.sessions.count == 1 && s.fixture.model.page == .terminal }
        #expect(s.window.sheet == nil)
        coordinator.open(row: try #require(s.displayRow(of: hostIDs[2])))
        try await s.until { s.window.sheet == .editor }
        #expect(s.stores.editor.snapshot.id == hostIDs[2])
        #expect(s.stores.sessions.snapshot.sessions.count == 1)
    }

    @Test(arguments: [false, true]) func staleMenuActionsReportDeletion(pin: Bool) async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        let id = hostIDs[1]
        table.selectRowIndexes([try #require(s.displayRow(of: id))], byExtendingSelection: false)
        let menu = try #require(table.actionSource)
        let stale: Int
        if pin {
            func item(_ identifier: String) throws -> Int {
                coordinator.menuNeedsUpdate(menu)
                return try #require(menu.items.firstIndex { $0.identifier?.rawValue == identifier })
            }
            let pins = s.fixture.app.pins()
            menu.performActionForItem(at: try item("host-action-pin"))
            try await s.until { pins.state().rows.map(\.connection) == [id] }
            menu.performActionForItem(at: try item("host-action-unpin"))
            try await s.until { pins.state().rows.isEmpty }
            stale = try item("host-action-pin")
        } else {
            coordinator.menuNeedsUpdate(menu)
            stale = try #require(menu.items.firstIndex { [.favorite, .unfavorite].contains($0.representedObject as? HostAction) })
        }
        try await s.fixture.app.hosts().delete(ids: [id], keep: [])
        menu.performActionForItem(at: stale)
        try await s.until { s.window.overviewStatus.error?.isEmpty == false }
        try await s.until { s.displayRow(of: id) == nil && table.numberOfRows == s.hosts.displayCount }
        #expect(s.hosts.address(id: id).isEmpty)
        s.actions.copyAddress(id)
        #expect(s.pasteboard.copied.isEmpty)
    }

    @Test(arguments: [false, true]) func deletionConfirmsAndOffersRevocation(deployed: Bool) async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (_, coordinator) = try await s.loaded()
        let id = hostIDs[deployed ? 4 : 1]
        if deployed {
            let keys = s.stores.keys
            keys.select(id: Fixture.Showcase.spareKey)
            let target = try #require(keys.snapshot.targets.first { $0.connection == id })
            try await keys.deploy(key: Fixture.Showcase.spareKey, connection: id, target: target.target).get()
        }
        let row = try #require(s.displayRow(of: id))
        let host = try #require(coordinator.host(at: row))
        s.confirmer.answers = deployed ? [.action, .cancel] : [.cancel]
        #expect(!(await s.actions.delete([host])))
        #expect(s.hosts.snapshot.total == Fixture.Showcase.total)
        if deployed {
            #expect(s.confirmer.asked.map(\.identifier) == ["host-delete", "delete-revoke"])
            #expect(s.fixture.app.mockCalls(call: MockCall.revoke) == 0)
        } else {
            #expect(s.confirmer.asked.last?.title == L("ui-host-delete-confirm", ["name": host.name]))
            #expect(s.confirmer.asked.last?.message == L("ui-host-delete-note"))
        }
        #expect(await s.actions.delete([host]))
        #expect(s.hosts.snapshot.total == Fixture.Showcase.total - 1)
        #expect(s.confirmer.asked.count == (deployed ? 4 : 2))
        #expect(s.fixture.app.mockCalls(call: MockCall.revoke) == (deployed ? 1 : 0))
        #expect(s.window.overviewStatus.error == nil)
    }

    @Test func deletingAnUnselectedHostPreservesTheOtherSelections() async throws {
        let s = try await TableScene.make(.populated(connections: 3, groups: 1))
        defer { s.close() }
        let (table, coordinator) = try await s.loaded(total: 3)
        let rows = (0..<table.numberOfRows).filter { coordinator.host(at: $0) != nil }
        let selected = IndexSet(rows.prefix(2))
        table.selectRowIndexes(selected, byExtendingSelection: false)
        let ids = coordinator.selection.map(\.id)
        try #require(ids.count == 2)
        let other = try #require(rows.last.flatMap(coordinator.host(at:)))
        #expect(await s.actions.delete([other]))
        try await s.until { table.numberOfRows == s.hosts.displayCount }
        #expect(table.selectedRowIndexes == selected)
        #expect(coordinator.selection.map(\.id) == ids)
    }

    @Test func selectionFollowsHosts() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        let row = try #require(s.displayRow(of: hostIDs[1]))
        let other = try #require(s.displayRow(of: hostIDs[2]))
        table.selectRowIndexes([row, other], byExtendingSelection: false)
        #expect(s.hosts.selected == nil)
        table.selectRowIndexes([row], byExtendingSelection: false)
        #expect(s.hosts.selected?.id == hostIDs[1])
        let favorite = try #require(s.hosts.selected).favorite
        try await s.fixture.app.hosts().setFavorite(ids: [hostIDs[1]], favorite: !favorite)
        try await s.until { s.hosts.selected?.favorite == !favorite && coordinator.host(at: row)?.favorite == !favorite }
        #expect(coordinator.selection.map(\.id) == [hostIDs[1]])
        try await s.hosts.setTags(id: hostIDs[5], tags: ["x"]).get()
        try await s.until { table.numberOfRows == s.hosts.displayCount && s.hosts.row(at: 0) != nil }
        #expect(coordinator.selection.map(\.id) == [hostIDs[1]])
        #expect(table.selectedRowIndexes == [row])

        try await s.hosts.setSort(column: "name", ascending: false).get()
        try await s.until { coordinator.selection.isEmpty }
        #expect(table.selectedRowIndexes.isEmpty)
        coordinator.copySelected()
        coordinator.deleteSelected()
        #expect(s.pasteboard.copied.isEmpty)
        #expect(s.confirmer.asked.isEmpty)

        let moved = try #require(s.displayRow(of: hostIDs[1]))
        table.selectRowIndexes([moved], byExtendingSelection: false)
        let above = try #require((0..<moved).compactMap { coordinator.host(at: $0) }.first)
        try await s.fixture.app.hosts().delete(ids: [above.id], keep: [])
        try await s.until { coordinator.selection.isEmpty }
        #expect(table.selectedRowIndexes.isEmpty)
        coordinator.openSelected()
        #expect(s.fixture.model.page == .overview)
        #expect(s.window.sheet == nil)
    }

    private func table(in s: ShellScene) -> HostTableView? {
        TableScene.descendants(of: s.hosting).lazy.compactMap { $0 as? HostTableView }.first
    }

    @Test func sidebarUsesTheTableSelectionOnlyForSelectedHosts() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        s.window.expandedGroups.insert(Fixture.Showcase.production)
        let table = try #require(table(in: s))
        let coordinator = try #require(table.delegate as? HostTable.Coordinator)
        let sidebar = try #require(TableScene.descendants(of: s.hosting).compactMap { $0 as? SidebarTableView }.first)
        let owner = try #require(sidebar.coordinator)
        let group = Fixture.Showcase.production
        let id = try #require(s.stores.hosts.groupHost(group, at: 0)?.id)
        let stop = SidebarTable.Stop(key: .hosts(group), part: .main)
        try await s.until { owner.row(stop) != nil && (0..<table.numberOfRows).contains { coordinator.host(at: $0)?.id == id } }
        let row = try #require(owner.row(stop))
        let indexes = (0..<table.numberOfRows).filter { coordinator.host(at: $0) != nil }
        let clicked = try #require(indexes.first { coordinator.host(at: $0)?.id == id })
        let others = IndexSet(indexes.filter { $0 != clicked }.prefix(2))
        table.selectRowIndexes(others, byExtendingSelection: false)
        for selected in [false, true] {
            if selected { table.selectRowIndexes([clicked], byExtendingSelection: true) }
            let menu = try #require(owner.menu(row: row))
            let ids = selected ? coordinator.selection.map(\.id) : [id]
            #expect(menu.items.compactMap { $0.representedObject as? HostAction } == s.stores.hosts.menu(ids: ids).map(\.action))
        }
    }

    @Test func overviewShotFollowsTheSelectedHostAtDesignWidth() async throws {
        let s = try await ShellScene.make(scenario: .overview)
        defer { s.close() }
        let content = try #require(s.frame.contentView)
        let layout = NSSize(width: 1440, height: 900)
        s.frame.setContentSize(layout)
        try #require(await s.fixture.app.mockOverview())
        let hosts = s.stores.hosts
        if !hosts.snapshot.grouped { try await hosts.setGrouped(true).get() }
        let monitor = s.stores.monitor
        try await s.fixture.waitUntil(seconds: 5) {
            monitor.usage.values.filter { !$0.cpuText.isEmpty && !$0.osText.isEmpty }.count == 5 && hosts.snapshot.alerting == 1
        }
        let table = try #require(table(in: s))
        let coordinator = try #require(table.delegate as? HostTable.Coordinator)
        let row = try #require((0..<table.numberOfRows).first {
            if case .connected = coordinator.host(at: $0)?.status { return true }
            return false
        })
        let id = try #require(coordinator.host(at: row)?.id)
        try await s.until { s.window.hostTable.hostID(at: row) == id }
        table.selectRowIndexes([row], byExtendingSelection: false)
        #expect(hosts.selected?.id == id)
        try await s.until { s.window.liveDocks["overview"]?.contains(.trailing) == true }
        try #require(s.window.dockAuto["overview"] == [])
        try await s.until { monitor.connection == id && monitor.host != nil }

        s.frame.setContentSize(NSSize(width: layout.width - 1, height: layout.height))
        try await s.until { s.window.dockAuto["overview"] == [.trailing] && monitor.connection == nil }
        let fitted = NSSize(width: 1280, height: 800)
        s.frame.setContentSize(fitted)
        content.setBoundsSize(layout)
        s.hosting.frame = content.bounds
        try await s.until { monitor.connection == id && monitor.host != nil }
        #expect(s.window.dockAuto["overview"] == [])
        #expect(hosts.selected?.id == id)
    }

    @Test func theDetailKeepsItsHostWhileTheCentreIsHidden() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let hosts = s.stores.hosts
        func select(_ id: String) throws {
            let table = try #require(table(in: s))
            let coordinator = try #require(table.delegate as? HostTable.Coordinator)
            let row = try #require((0..<table.numberOfRows).first { coordinator.host(at: $0)?.id == id })
            table.selectRowIndexes([row], byExtendingSelection: false)
            #expect(hosts.selected?.id == id)
        }
        try await s.until { (table(in: s)?.numberOfRows ?? 0) > 0 }
        try select(hostIDs[1])
        s.window.maximized.insert("overview")
        try await s.until { table(in: s) == nil }
        #expect(hosts.selected?.id == hostIDs[1])
        #expect(s.panels(.overview).contains { $0.id == "host-detail" })
        s.window.maximized.remove("overview")
        try await s.until { (table(in: s)?.numberOfRows ?? 0) > 0 }
        #expect(hosts.selected?.id == hostIDs[1])

        s.window.maximized.insert("overview")
        try await s.until { table(in: s) == nil }
        try await s.fixture.app.hosts().delete(ids: [hostIDs[1]], keep: [])
        try await s.until { hosts.selected == nil }

        s.window.maximized.remove("overview")
        try await s.until { (table(in: s)?.numberOfRows ?? 0) > 0 }
        try select(hostIDs[2])
        s.fixture.model.page = .terminal
        try await s.until { hosts.selected == nil }
    }

    @Test(arguments: [false, true]) func actionsBeforeCommitTargetNoOtherHost(click: Bool) async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        let shown = (0..<table.numberOfRows).map { coordinator.host(at: $0)?.id }
        s.hosts.setQuery("db")
        let row = try #require(shown.indices.first { row in
            guard let old = shown[row], let new = coordinator.host(at: row)?.id else { return false }
            return old != new
        })
        if click {
            let menu = NSMenu()
            coordinator.fill(menu, clicked: row)
            #expect(menu.items.isEmpty)
            coordinator.open(row: row)
        } else {
            table.selectRowIndexes([row], byExtendingSelection: false)
            #expect(coordinator.selection.allSatisfy { $0.id == shown[row] })
            coordinator.deleteSelected()
            coordinator.copySelected()
        }
        try await s.until { table.numberOfRows == s.hosts.displayCount }
        await s.drain()
        #expect(s.confirmer.asked.isEmpty)
        #expect(s.pasteboard.copied.isEmpty)
        #expect(coordinator.selection.isEmpty)
        #expect(table.selectedRowIndexes.isEmpty)
        #expect(s.fixture.model.page == .overview)
        #expect(s.window.sheet == nil)
        #expect(s.stores.sessions.snapshot.sessions.isEmpty)
    }

    @Test func selectionResolvesAgainstOneSnapshot() async throws {
        let s = try await TableScene.make(Fixture.large, recording: true)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded(total: 5000)
        let recorder = try #require(s.recorder)
        let rows = (0..<table.numberOfRows).filter { if case .host = s.hosts.item(at: $0) { true } else { false } }
        let picked = IndexSet([rows[0], rows[rows.count - 2], rows[rows.count - 1]])
        let revision = s.hosts.snapshot.revision
        recorder.advanceAtNextPage()
        table.selectRowIndexes(picked, byExtendingSelection: false)
        #expect(s.hosts.snapshot.revision != revision)
        try await s.until { table.selectedRowIndexes.isEmpty }
        #expect(coordinator.selection.isEmpty)
    }

    @Test func findingTheSelectionReadsNoFurther() async throws {
        let s = try await TableScene.make(Fixture.large, recording: true)
        defer { s.close() }
        let (table, _) = try await s.loaded(total: 5000)
        let first = try #require((0..<table.numberOfRows).first { if case .host = s.hosts.item(at: $0) { true } else { false } })
        table.selectRowIndexes([first], byExtendingSelection: false)
        s.mount.on = false
        try await s.until { s.table == nil }
        let before = try #require(s.recorder).limits.count
        s.mount.on = true
        _ = try await s.loaded(total: 5000)
        #expect(s.window.hostTable.table?.selectedRowIndexes == [first])
        #expect(try #require(s.recorder).limits.count - before <= 1)
    }

    @Test func theCoreHearsOfTheBatchWhenItChanges() async throws {
        let s = try await TableScene.make(Fixture.populated, recording: true)
        defer { s.close() }
        let recorder = try #require(s.recorder)
        _ = try await s.loaded(total: 3)
        #expect(recorder.batches.isEmpty)
        s.window.batch.active = true
        s.window.leaveBatch()
        s.window.leaveBatch()
        #expect(recorder.batches == [true, false])
    }

    @Test func theBatchEndsWithTheLastHost() async throws {
        let s = try await TableScene.make(Fixture.populated)
        defer { s.close() }
        _ = try await s.loaded(total: 3)
        s.window.batch.active = true
        let ids = s.hosts.commandTargets().map(\.id)
        try await s.hosts.delete(ids: ids, keep: []).get()
        try await s.until { s.hosts.snapshot.content == .empty && !s.window.batch.active }
    }

    @Test func copyAddress() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        let (table, coordinator) = try await s.loaded()
        table.selectRowIndexes([try #require(s.displayRow(of: hostIDs[0]))], byExtendingSelection: false)
        let menu = try #require(table.actionSource)
        coordinator.menuNeedsUpdate(menu)
        let copy = try #require(menu.items.firstIndex { $0.representedObject as? HostAction == .copyAddress })
        menu.performActionForItem(at: copy)
        let address = s.hosts.address(id: hostIDs[0])
        #expect(!address.isEmpty)
        try await s.until { s.pasteboard.copied == [address] }
        coordinator.copySelected()
        #expect(s.pasteboard.copied == [address, address])
    }

    @Test func scrollingToTheLastHostAndChangingLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await TableScene.make(Fixture.large)
            defer { s.close() }
            let (table, coordinator) = try await s.loaded(total: 5000)
            let probe = s.window.hostTable
            probe.scroll(toDisplayRow: probe.displayRowCount - 1)
            try await s.until { table.rows(in: table.visibleRect).contains(table.numberOfRows - 1) }
            await s.actions.record.setVisible("last_used", true)
            try await s.until { s.column("last_used")?.isHidden == false }
            table.layoutSubtreeIfNeeded()
            let visible = table.rows(in: table.visibleRect)
            let host = try #require((visible.lowerBound..<visible.upperBound).first { coordinator.host(at: $0) != nil })
            let column = table.column(withIdentifier: NSUserInterfaceItemIdentifier("last_used"))
            let text = { (table.view(atColumn: column, row: host, makeIfNecessary: false) as? TextCell)?.label.stringValue }
            let id = try #require(coordinator.host(at: host)?.id)
            table.selectRowIndexes([host], byExtendingSelection: false)
            let origin = table.visibleRect.origin
            s.usage([usage(id, cpu: 200, cpuText: "20%")])
            await s.drain()
            #expect(table.visibleRect.origin == origin && table.selectedRow == host)
            let before = try #require(text())
            try await s.fixture.speaking("zh-Hans") {
                try await s.until { text() != before && text() == coordinator.host(at: host)?.lastUsed }
            }
        }
    }

    @Test func sessionCountsAndConnectionStatesFollowTheLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await TableScene.make(Fixture.showcase)
            defer { s.close() }
            let (table, coordinator) = try await s.loaded()
            var host = try #require(coordinator.host(at: 1))
            s.usage([usage(host.id, cpu: 230, cpuText: "23%", cpuReadingLevel: .alert)])
            let name = NameCell()
            name.show(host, theme: s.settings.theme)
            #expect(name.label.accessibilityValue() == host.statusText)
            #expect(name.label.accessibilityLabel() == host.name)
            try await s.fixture.speaking("zh-Hans") {
                try await s.until {
                    s.cell(host.id, "cpu", as: UsageCell.self)?.accessibilityValue() as? String == MonitorPanel.spoken("23%", .alert)
                }
                let section = try #require(s.hosts.snapshot.sections.first)
                let title = { (coordinator.tableView(table, viewFor: nil, row: 0) as? TextCell)?.label.stringValue }
                try await s.until { title() == "\(section.title)  \(section.count)" }
                let cell = StatusCell()
                (host.status, host.statusText) = (.connected(sessions: 3), labelCount(id: "ui-host-status-sessions", n: 3))
                cell.show(host, theme: s.settings.theme)
                #expect(cell.accessibilityLabel() == host.statusText)
                #expect(cell.accessibilityHelp() == host.statusText)
                #expect(cell.caption(host.status)?.text == labelCount(id: "ui-host-sessions-n", n: 3))
            }
        }
    }

    @Test func emptyStates() async throws {
        let (fixture, stores) = try await Fixture.stores(.firstRun)
        defer { fixture.model.shutdown() }
        fixture.model.finishWelcome()
        try await fixture.waitUntil { fixture.model.screen == .shell && stores.hosts.snapshot.content == .empty }
        #expect(OverviewToolbar.emptyItems == [.new, .import])

        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        _ = try await s.loaded()
        #expect(s.hosts.snapshot.content == .table)
        s.hosts.setQuery("zzz")
        #expect(s.hosts.snapshot.content == .noMatch)
        try await s.until { s.table?.numberOfRows == 0 }
    }

    @Test func toolbarOverflow() async throws {
        let s = try await TableScene.make(Fixture.showcase)
        defer { s.close() }
        _ = try await s.loaded()
        AX.enable(true)
        defer { AX.enable(false) }
        let toolbar = OverviewToolbar(actions: s.actions)
        let hosting = NSHostingView(rootView: toolbar.environment(s.settings).environment(s.window))
        hosting.sizingOptions = []
        s.frame.contentView = hosting

        let controls = ["overview-import", "overview-list", "overview-matrix", "overview-more", "overview-refresh", "overview-topology"]
        func visibleControls() -> [String] {
            hosting.layoutSubtreeIfNeeded()
            return AX.all(in: s.frame).compactMap { AX.identifier($0) }.filter { controls.contains($0) }.sorted()
        }
        let fullControls = ["overview-import", "overview-list", "overview-matrix", "overview-refresh", "overview-topology"]
        let partly = ["overview-list", "overview-matrix", "overview-more", "overview-topology"]
        func width(_ folded: OverviewToolbar.Fold) -> CGFloat {
            let row = OverviewToolbar.Row(actions: s.actions, folded: folded)
            return NSHostingView(rootView: row.environment(s.settings).environment(s.window)).fittingSize.width
        }
        let (full, folded) = (width(.nothing), width(.actions))
        for (width, expected) in [(full, fullControls), (full - 8, partly), (folded - 8, ["overview-more"]), (full, fullControls)] {
            s.frame.setContentSize(NSSize(width: width, height: 400))
            try await s.fixture.waitUntil { visibleControls() == expected }
        }
        for mode in [OverviewMode.matrix, .topology] {
            s.settings.setOverviewMode(mode)
            try await s.fixture.waitUntil { visibleControls() == fullControls }
        }
    }

    @Test func usageCellsDistinguishReadingsMissingValuesAndUnmonitoredHosts() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        for column in ["load", "network", "uptime"] { await s.actions.record.setVisible(column, true) }
        let (a, b) = (hostIDs[0], hostIDs[1])
        s.usage([
            usage(a, cpu: 230, cpuText: "23%", load: "0.92", network: "1.2 MB/s / 340 KB/s", uptime: "3d 4h", note: "Starting"),
            usage(b, cpu: 50, cpuText: "5%"),
            usage(hostIDs[2], cpuReadingLevel: .alert),
        ])
        _ = try await s.loaded()
        try await s.until { s.column("network")?.isHidden == false && s.cell(a, "network", as: TextCell.self) != nil }
        let cpu = try #require(s.cell(a, "cpu", as: UsageCell.self))
        #expect(cpu.content?.text == "23%" && cpu.content?.fraction == 0.23)
        #expect(cpu.accessibilityHelp() == "Starting")
        #expect(s.cell(b, "cpu", as: UsageCell.self)?.content?.text == "5%")
        for (column, text) in [("load", "0.92"), ("network", "1.2 MB/s / 340 KB/s"), ("uptime", "3d 4h")] {
            let cell = try #require(s.cell(a, column, as: TextCell.self))
            #expect(cell.label.stringValue == text)
            #expect(cell.label.accessibilityHelp() == "Starting")
        }
        #expect(s.column("disk")?.headerCell.accessibilityHelp() == L("ui-host-disk-help"))
        let empty = try #require(s.cell(hostIDs[2], "cpu", as: UsageCell.self))
        #expect(empty.content?.fraction == nil && empty.content?.level == .normal)
        #expect(empty.accessibilityValue() as? String == "\u{2014}")
        #expect(s.cell(hostIDs[2], "load", as: TextCell.self)?.label.stringValue == "\u{2014}")
        s.usage([])
        await s.drain()
        #expect(cpu.content == nil)
        #expect(cpu.accessibilityHelp() == nil)
        #expect((cpu.accessibilityValue() as? String ?? "").isEmpty)
        let load = try #require(s.cell(hostIDs[0], "load", as: TextCell.self))
        #expect(load.label.stringValue == "")
        #expect(load.accessibilityHelp() == nil)
        #expect((load.label.accessibilityValue() ?? "").isEmpty)
    }

    @Test func resourceStateChangesClearThePreviousPresentation() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let id = hostIDs[0]
        var reading = usage(id, cpu: 0, cpuText: "0%")
        reading.stale = true
        s.usage([reading])
        _ = try await s.loaded()
        let cpu = try #require(s.cell(id, "cpu", as: UsageCell.self))
        let name = try #require(s.cell(id, "name", as: NameCell.self))
        let row = try #require(cpu.superview as? OverviewRowView)
        #expect(name.stale && cpu.content?.stale == true)
        #expect(cpu.content?.fraction == 0)
        reading.stale = false
        reading.failure = "No data"
        s.usage([reading])
        try await s.until { !row.merged.isHidden && row.merged.stringValue.contains("No data") }
        #expect(!name.stale && cpu.content == nil)
        reading.failure = ""
        s.usage([reading])
        try await s.until { row.merged.isHidden && cpu.content?.text == "0%" }
    }

    @Test func spokenUsageLevels() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let levels: [(MonitorLevel, String)] = [(.normal, "23%"), (.high, "23%, High"), (.alert, "23%, Alert")]
        s.usage(levels.indices.map { usage(hostIDs[$0], cpu: 230, cpuText: "23%", cpuReadingLevel: levels[$0].0) })
        _ = try await s.loaded()
        for (index, (_, value)) in levels.enumerated() {
            let cell = try #require(s.cell(hostIDs[index], "cpu", as: UsageCell.self))
            #expect(cell.accessibilityValue() as? String == value)
            #expect(cell.accessibilityLabel() == s.column("cpu")?.title)
        }
    }

    @Test func anOldColumnRecordGainsTheUsageColumns() async throws {
        let old = ["status", "name", "host", "user", "port", "group", "tags", "last_used", "auth"]
        let record = old.map {
            ColumnState(id: $0, visible: $0 != "group", userSet: $0 == "group", width: $0 == "host" ? 250 : nil)
        }
        let s = try await TableScene.make(Fixture.showcase, width: 2400, record: record)
        defer { s.close() }
        let shown = ["os", "cpu", "memory", "disk", "latency", "actions"]
        _ = try await s.loaded()
        try await s.until { s.column("cpu")?.isHidden == false }
        #expect(shown.allSatisfy { s.column($0)?.isHidden == false })
        #expect(s.column("uptime")?.isHidden == true)
        #expect(s.column("host").map { abs($0.width - 250 * CGFloat(s.settings.theme.metrics.scale)) < 0.5 } == true)
        #expect(s.stored == record)
    }

    @Test func aNewTableSelectsTheHostChosenWithoutIt() async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        s.mount.on = false
        try await s.until { s.table == nil }
        s.hosts.selected = s.hosts.host(hostIDs[3])
        s.mount.on = true
        let (table, _) = try await s.loaded()
        try await s.until { s.window.hostTable.hostID(at: table.selectedRow) == hostIDs[3] }
        #expect(s.hosts.selected?.id == hostIDs[3])
    }

    @Test(arguments: [false, true]) func usageCatchesUpWhenShown(remount: Bool) async throws {
        let s = try await TableScene.make(Fixture.showcase, width: 1800)
        defer { s.close() }
        let host = hostIDs[0]
        s.usage([usage(host, cpu: 230, cpuText: "23%")])
        _ = try await s.loaded()
        #expect(s.cell(host, "cpu", as: UsageCell.self)?.content?.text == "23%")
        if remount {
            s.mount.on = false
            try await s.until { s.table == nil }
        } else {
            for id in UsageColumn.all { await s.actions.record.setVisible(id, false) }
            try await s.until { UsageColumn.all.allSatisfy { s.column($0)?.isHidden == true } }
        }
        s.usage([usage(host, cpu: 240, cpuText: "24%")])
        await s.drain()
        if remount {
            s.mount.on = true
            _ = try await s.loaded()
        } else {
            await s.actions.record.setVisible("cpu", true)
            try await s.until { s.column("cpu")?.isHidden == false }
        }
        try await s.until { s.cell(host, "cpu", as: UsageCell.self)?.content?.text == "24%" }
    }
}
