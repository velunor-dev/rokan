// Overview and host actions. Keep HostTable mounted for empty query results so the probe sees every commit.
// Derive the centre minimum at zero available width to avoid feedback from sidebar collapse. Leave usage
// observation to HostTable. Without a host for the table the cards stand alone, without its header. Check the lock
// generation before presenting a prepared editor and route deletions through RevokeFlow so outstanding deployments
// are accounted for. A terminal is opened on the session that the host has, only the button that says so ends it.
// A session that failed has a reason to show, but no files: those open a new one.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct HostActions {
    static let table = "hosts"

    let model: AppModel
    let pins: Pins
    let hosts: HostsStore
    let editor: EditorStore
    let keys: KeysStore
    let settings: SettingsStore
    let window: WindowState
    let status: PickStatus
    let confirmer: any Confirmer
    let pasteboard: any RokanKit.Pasteboard

    var record: ColumnRecord {
        ColumnRecord(table: Self.table, defs: hosts.snapshot.columns, settings: settings, status: status)
    }

    func columns() -> [HostColumn] {
        var columns = record.columns()
        if let index = columns.firstIndex(where: { $0.id == "actions" }) {
            var actions = columns.remove(at: index)
            actions.visible = true
            columns.append(actions)
        }
        return columns
    }

    func fitColumns() {
        guard let table = window.hostTable.table, let owner = table.delegate as? HostTable.Coordinator else { return }
        for (index, column) in table.tableColumns.enumerated() where !column.isHidden {
            column.width = owner.tableView(table, sizeToFitWidthOfColumn: index)
        }
        owner.headerChanged()
    }

    @discardableResult private func run(_ work: () async -> String?) async -> String? {
        let pick = status.start()
        let error = await work()
        status.finish(pick, error: error)
        return error
    }

    func open(_ id: String) async {
        await run { await window.open(host: id, hosts: hosts, editor: editor, app: model) }
    }

    func connection(_ host: HostRow) async {
        switch host.status {
        case .idle: await open(host.id)
        case .connecting(let session): hosts.cancelConnection(session: session)
        case .reconnecting(let session, _, _): hosts.stopReconnecting(session: session)
        case .loginFailed: await perform(.edit, rows: [host])
        case .failed(let session): await run { hosts.retry(session: session) }
        case .hostKey(let session, _): hosts.focus(session: session)
        case .connected, .background(_, terminal: true): await terminal(host.id)
        case .background(reason: nil, _): hosts.disconnect(id: host.id)
        case .background: hosts.retryInBackground(id: host.id)
        }
    }

    private func edit(_ open: () async -> Result<Void, StoreError>) async {
        let lock = model.lockGeneration
        await run {
            if case .failure(let error) = await open() { return error.message }
            if model.lockGeneration == lock { window.sheet = .editor }
            return nil
        }
    }

    func newConnection() async {
        let group: String? = if case .group(let id) = hosts.snapshot.scope { id } else { nil }
        await edit { await editor.open(id: nil, group: group) }
    }

    func importHosts() {
        window.openImporter(hosts.snapshot.total == 0 ? .sshConfig : nil)
    }

    func refresh() async {
        model.tunnels.update { $0.refreshTopology() }
        await run { await hosts.reload().message }
    }

    func toggle(_ filter: HostStatusFilter) {
        hosts.setStatusFilter(hosts.snapshot.statusFilter == filter ? .all : filter)
    }

    func terminal(_ id: String) async {
        if !hosts.showTerminal(id: id) { await open(id) }
    }

    func files(_ id: String) async {
        switch hosts.hosts.row(id: id)?.status {
        case .failed, .loginFailed: await open(id)
        default: await terminal(id)
        }
        if model.page == .terminal { await window.showFiles(settings: settings) }
    }

    func perform(_ action: HostAction, rows: [HostRow]) async {
        let ids = rows.map(\.id)
        guard let id = ids.first else { return }
        switch action {
        case .connect: await open(id)
        case .edit: await edit { await editor.open(id: id, group: nil) }
        case .duplicateConnection: await edit { await editor.duplicate(id: id) }
        case .favorite, .unfavorite: await run { await hosts.setFavorite(ids: ids, favorite: action == .favorite).message }
        case .pinToMenuBar, .unpinFromMenuBar:
            guard ids.count == 1 else { return }
            await run {
                do {
                    if action == .pinToMenuBar { try await pins.pin(connection: id) }
                    else { try await pins.unpin(connection: id) }
                    return nil
                } catch {
                    return error.message
                }
            }
        case .copyAddress: copyAddress(id)
        case .routeTest: window.route = .host(connection: id)
        case .forwardToHost: model.tunnels.update { $0.openBetween(entry: id, target: nil) }
        case .monitorLatency: model.latency.update { $0.openMutual(hosts: ids) }
        case .openTerminal: await terminal(id)
        case .openFiles: await files(id)
        case .openPreview, .closePreview: model.desktops.allowPreview(id, on: action == .openPreview)
        case .disconnect: hosts.disconnect(id: id)
        case .moveToGroup: break
        case .delete: await delete(rows)
        }
    }

    func act(_ action: TileAction, on host: HostRow, monitor: MonitorStore) async {
        switch action {
        case .installAgent, .updateAgent:
            select(desktop: host)
            await run {
                do {
                    try await monitor.installAgent(connection: host.id)
                    return nil
                } catch { return error.message }
            }
        case .openPreview: model.desktops.allowPreview(host.id, on: true)
        case .connect:
            if hosts.hosts.requiresEdit(id: host.id) {
                await perform(.edit, rows: [host])
            } else {
                await run { await hosts.connectInBackground(id: host.id).message }
            }
        case .host: await connection(host)
        }
    }

    func select(desktop host: HostRow) {
        hosts.selected = host
    }

    func chooseNone() {
        window.hostTable.table?.deselectAll(nil)
        hosts.selected = nil
    }

    func copyAddress(_ id: String) {
        let address = hosts.address(id: id)
        guard !address.isEmpty else { return }
        pasteboard.copy(address)
    }

    func move(_ rows: [HostRow], group: String?) async {
        let ids = rows.map(\.id)
        await run {
            await model.ai.approving(using: confirmer) { await hosts.moveToGroup(ids: ids, group: group, approval: $0) }.message
        }
    }

    @discardableResult func delete(_ rows: [HostRow]) async -> Bool {
        let message = rows.count == 1 ? rows[0].name : labelCount(id: "hosts-count", n: UInt32(rows.count))
        let confirmation = Confirmation(
            title: L("ui-host-delete-confirm", ["name": message]), message: L("ui-host-delete-note"), action: L("ui-delete"), cancel: L("ui-cancel"),
            identifier: "host-delete"
        )
        let generation = model.lockGeneration
        guard await confirmer.confirm(confirmation) else { return false }
        model.syncLock()
        guard generation == model.lockGeneration else { return false }
        let ids = rows.map(\.id)
        let flow = RevokeFlow(keys: keys, app: model, confirmer: confirmer)
        var outcome = RevokeStep.cancelled
        await run {
            outcome = await hosts.delete(ids: ids, using: flow)
            return outcome.failure
        }
        if outcome == .done, !Set(ids).isDisjoint(with: window.hostTable.selection.lazy.map(\.id)) {
            window.hostTable.table?.deselectAll(nil)
        }
        return outcome == .done
    }

    func sort(column id: String) async {
        guard hosts.snapshot.columns.contains(where: { $0.id == id && $0.sortable }) else { return }
        let current = hosts.snapshot.sort
        await run { await hosts.setSort(column: id, ascending: current.column == id ? !current.ascending : true).message }
    }

    func setGrouped(_ grouped: Bool) async {
        await run { await hosts.setGrouped(grouped).message }
    }
}

public struct OverviewPage: View {
    @Environment(AppModel.self) private var model
    @Environment(HostsStore.self) private var hosts
    @Environment(ImportStore.self) private var importer
    @Environment(EditorStore.self) private var editor
    @Environment(KeysStore.self) private var keys
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(MonitorStore.self) private var monitor
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.centerWithoutSide) private var full
    @State private var width: CGFloat = 0
    @State private var columnsAt: CGPoint?

    public init() {}

    public var body: some View {
        let theme = settings.theme
        let actions = HostActions(
            model: model, pins: model.pins, hosts: hosts, editor: editor, keys: keys, settings: settings, window: window, status: window.overviewStatus,
            confirmer: confirmer, pasteboard: pasteboard
        )
        let snapshot = hosts.snapshot
        let content = snapshot.content
        let columns = actions.columns()
        let scale = CGFloat(theme.metrics.scale)
        let mode = window.batch.active ? .list : settings.overviewMode
        let table = content == .noMatch || content == .table && (snapshot.shown > 0 || snapshot.desktops == 0)
        let minWidth = mode == .list && table ? HostColumns.minWidth(columns, available: 0, scale: scale) : 0
        VStack(alignment: .leading, spacing: 0) {
            if content == .noMatch || content == .table {
                if window.batch.active {
                    BatchHeader()
                } else {
                    header(actions, snapshot: snapshot)
                }
            }
            errors(snapshot)
            switch content {
            case .loading:
                Color.clear
            case .empty:
                Text(snapshot.title)
                    .font(Font(theme.font(.title)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .padding(.horizontal, theme.spacing(3))
                    .frame(height: CGFloat(theme.metrics.h44))
                    .accessibilityIdentifier("overview-title")
                emptyState(actions)
            case .noMatch, .table:
                Group {
                    switch mode {
                    case .matrix: LatencyMatrixView(actions: actions)
                    case .topology: TopologyView(actions: actions)
                    case .list:
                        GeometryReader { proxy in
                            VStack(spacing: 0) {
                                if snapshot.desktops > 0 { desktops(actions, columns: columns, room: proxy.size, table: table) }
                                if table {
                                    HostTable(actions: actions, monitor: monitor, snapshot: snapshot, columns: columns, theme: theme, width: width,
                                              checked: window.batch.active ? window.batch.checked : nil)
                                        .opensColumns(at: $columnsAt)
                                        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                                }
                            }
                        }
                        .background { if snapshot.desktops > 0 { Blank(click: actions.chooseNone) } }
                        .columnChooser(at: $columnsAt) { ColumnChooser(actions: actions, table: table, close: $0) }
                        .onDisappear { columnsAt = nil }
                    }
                }
                .modifier(ContentEntrance(id: mode))
                .overlay {
                    if content == .noMatch {
                        NoMatches(title: L("ui-hosts-no-match"), page: "overview", detail: snapshot.noMatchNote) {
                            hosts.setQuery("")
                            hosts.setStatusFilter(.all)
                            hosts.setScope(.all)
                        }
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: minWidth, initial: true) { window.centerMin["overview"] = minWidth }
        .onAppear { window.batch.hosts = hosts }
        .onChange(of: content == .empty, initial: true) { _, empty in if empty { window.batch.reset() } }
    }

    private func desktops(_ actions: HostActions, columns: [HostColumn], room: CGSize, table: Bool) -> some View {
        let theme = settings.theme
        let snapshot = hosts.snapshot
        let chosen = columns.filter(\.visible).map(\.id).filter(DesktopCards.reads.contains)
        let grid = DesktopGrid(width: room.width, full: full, count: Int(snapshot.desktops), metrics: chosen.contains(where: UsageColumn.bars.contains), theme: theme)
        let sections = snapshot.sections.count
        let needed = CGFloat(theme.metrics.h28) * CGFloat(1 + sections) + CGFloat(theme.metrics.h32) * CGFloat(hosts.displayCount - sections)
        return DesktopCards(actions: actions, columns: chosen, grid: grid, height: grid.height(room: room.height, table: table ? needed : 0), columnsAt: $columnsAt)
    }

    private func header(_ actions: HostActions, snapshot: HostsSnapshot) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            Text(snapshot.title)
                .font(Font(theme.font(.title)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .layoutPriority(2)
                .accessibilityIdentifier("overview-title")
            ViewThatFits(in: .horizontal) {
                SegControl(
                    labelID: "ui-panel-filter",
                    choices: snapshot.filters.map {
                        Choice(value: $0.filter, title: $0.title, identifier: "overview-filter-\($0.filter)", detail: "\($0.count)")
                    },
                    selected: snapshot.statusFilter, pick: actions.toggle
                )
                .fixedSize()
                RokanMenu(title: L("ui-panel-filter")) {
                    for item in snapshot.filters {
                        MenuEntry.choice(title: "\(item.title) \(item.count)", checked: snapshot.statusFilter == item.filter) { actions.toggle(item.filter) }
                    }
                } label: {
                    Image(icon: .funnel).glyph(CGFloat(theme.metrics.icon))
                }
                .accessibilityLabel(L("ui-panel-filter"))
                .fixedSize()
            }
            .layoutPriority(2)
            Spacer(minLength: theme.spacing(2))
            OverviewToolbar(actions: actions)
                .layoutPriority(1)
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(minWidth: 0, maxWidth: .infinity)
        .frame(height: CGFloat(theme.metrics.h44))
    }

    @ViewBuilder private func errors(_ snapshot: HostsSnapshot) -> some View {
        if let error = window.batch.error { errorLine(error, identifier: "batch-error") }
        if let error = snapshot.refreshError {
            errorLine(error, identifier: "overview-refresh-error")
        }
        if let error = window.overviewStatus.error {
            errorLine(error, identifier: "overview-error")
        }
    }

    private func errorLine(_ text: String, identifier: String) -> some View {
        let theme = settings.theme
        return ErrorText(text: text)
            .lineLimit(1)
            .padding(.horizontal, theme.spacing(3))
            .padding(.bottom, theme.spacing(1))
            .accessibilityIdentifier(identifier)
    }

    private func emptyState(_ actions: HostActions) -> some View {
        let theme = settings.theme
        return VStack(spacing: theme.spacing(3)) {
            WelcomeIcon()
            Text(L("ui-empty-overview"))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
            Text(L("ui-empty-hosts-note"))
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary))
            HStack(spacing: theme.spacing(2)) {
                ForEach(OverviewToolbar.emptyItems, id: \.self) { item in
                    ToolbarButton(item: item, actions: actions)
                }
                if let count = importer.snapshot.sources.first(where: { $0.kind == .sshConfig && $0.available })?.count {
                    Text(labelCount(id: "ui-empty-configs", n: count))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                }
            }
            HStack(spacing: theme.spacing(2)) {
                RestoreBackupButton(identifier: "overview-restore")
                CloudRestoreButton()
            }
            .buttonStyle(RokanButtonStyle(kind: .text))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("overview-empty")
    }
}
