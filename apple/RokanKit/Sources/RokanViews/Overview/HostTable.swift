// Virtualized overview table. Resolve gestures against the displayed snapshot and retain selected host identities
// across commits. Fetching a block can advance the snapshot mid-commit. An empty remounted table must not erase
// the inspector's selection by itself: a new table takes over the chosen host if it shows it, and lets it go if it is
// filtered out or in a folded group, as folding the group in the table does.
//
// The cards of the Windows hosts share the selection. The table lets go of its rows when a card is chosen, without
// taking the choice back, and keeps out of it while the chosen host has a card. Rows shift when hosts move between the
// cards and the table, so the selection is then found again by host ID.
//
// Register usage and visibility observation outside SwiftUI updates. Reading monitor state while configuring cells
// would subscribe the table and let a sample undo a header drag. Refresh existing cells by bound host ID without
// resolving rows. Defer hidden updates and take the latest usage when visible. Accept the proposed size to avoid
// measuring every visible cell's constraints.
// shortcut: autosizing measures loaded rows only, use a model width index if offscreen values must also fit.
// shortcut: a moved selection is cleared rather than followed, since Rust has no map from connection IDs to display
// rows; follow it once Rust offers one.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor public final class HostTableProbe {
    public var onCommit: ((UInt64) -> Void)?
    public var onUsage: ((_ changed: Int) -> Void)?
    var reloads = 0
    var updates = 0
    weak var table: NSTableView?

    var selection: [HostRow] {
        (table?.delegate as? HostTable.Coordinator)?.selection ?? []
    }

    public func hostID(at row: Int) -> String? {
        (table?.delegate as? HostTable.Coordinator)?.resolve([row])?.first?.id
    }

    public var displayRowCount: Int {
        table?.numberOfRows ?? 0
    }

    public func scroll(toDisplayRow row: Int) {
        guard let table, let scroll = table.enclosingScrollView else { return }
        let clip = scroll.contentView
        var bounds = clip.bounds
        bounds.origin.y = table.rect(ofRow: row).minY - clip.contentInsets.top
        clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
        scroll.reflectScrolledClipView(clip)
    }
}

typealias HostColumn = LayoutColumn
typealias HostColumns = TableLayout

struct HostTable: NSViewRepresentable {
    let actions: HostActions
    let monitor: MonitorStore
    let snapshot: HostsSnapshot
    let columns: [HostColumn]
    let theme: Theme
    let width: CGFloat
    var checked: Set<String>?

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        context.coordinator.make()
    }

    func updateNSView(_ view: NSScrollView, context: Context) {
        (view.documentView as? MenuTableView)?.rowEffects = (theme.motion, context.environment.accessibilityReduceMotion)
        context.coordinator.update(self)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate, ColumnHeaderOwner {
        private struct Shape: Equatable {
            let columns: [ColumnDef]
            let theme: Theme
            let sections: [RokanCore.Section]
            let rows: Int
        }

        private var parent: HostTable
        private let selectAll = BatchCheck()
        private var batch: BatchState? { parent.checked == nil ? nil : parent.actions.window.batch }
        private let table = HostTableView()
        private var shape: Shape?
        private var revision: UInt64?
        private var owed = false
        private var desktops: [String] = []
        private var usage: [String: HostUsage] = [:]
        fileprivate(set) var selection: [HostRow] = [] {
            didSet {
                guard !(oldValue.isEmpty && selection.isEmpty) else { return }
                let selected = selection.count == 1 ? selection[0] : nil
                if selected == nil && card { return }
                if hosts.selected != selected { hosts.selected = selected }
            }
        }

        init(_ parent: HostTable) {
            self.parent = parent
        }

        private var hosts: HostsStore {
            parent.actions.hosts
        }

        private var card: Bool {
            hosts.selected.map { selected in hosts.desktops().contains { $0.id == selected.id } } ?? false
        }

        func make() -> NSScrollView {
            let scroll = OverlayScrollView()
            scroll.hasVerticalScroller = true
            scroll.hasHorizontalScroller = true
            scroll.autohidesScrollers = true
            table.headerView = ColumnHeaderView()
            table.style = .plain
            table.gridStyleMask = []
            table.intercellSpacing = .zero
            table.columnAutoresizingStyle = .noColumnAutoresizing
            table.allowsMultipleSelection = true
            table.floatsGroupRows = true
            table.dataSource = self
            table.delegate = self
            table.target = self
            table.doubleAction = #selector(doubleClick(_:))
            let menu = NSMenu(title: L("ui-panel-hosts"))
            menu.autoenablesItems = false
            menu.delegate = self
            table.actionSource = menu
            table.setAccessibilityIdentifier("hosts-table")
            scroll.documentView = table
            parent.actions.window.hostTable.table = table
            observe({ _ = $0.hosts.snapshot }, then: { $0.commit() })
            RunLoop.main.perform { [weak self] in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.observe({ _ = $0.parent.monitor.usage }, then: { $0.followUsage() })
                    self.observe({ _ = $0.parent.actions.window.visible }, then: { $0.catchUp() })
                    self.followUsage()
                }
            }
            return scroll
        }

        private func observe(
            _ read: @escaping @MainActor @Sendable (Coordinator) -> Void, then act: @escaping @MainActor @Sendable (Coordinator) -> Void
        ) {
            withObservationTracking {
                read(self)
            } onChange: { [weak self] in
                RunLoop.main.perform {
                    MainActor.assumeIsolated {
                        guard let self else { return }
                        self.observe(read, then: act)
                        act(self)
                    }
                }
            }
        }

        func update(_ parent: HostTable) {
            let batchChanged = self.parent.checked != parent.checked
            self.parent = parent
            parent.actions.window.hostTable.updates += 1
            let shown = shownColumns
            TableLayout.apply(fitted, to: table, width: parent.width, sort: parent.snapshot.sort, theme: parent.theme)
            table.setHeaderTooltips([
                "disk": "ui-host-disk-help", "load": "ui-tip-col-load",
                "latency": "ui-tip-col-latency", "network": "ui-tip-col-network",
                "auth": "ui-tip-col-auth", "uptime": "ui-tip-col-uptime"
            ])
            if shownColumns != shown { layOutRows() }
            commit()
            if batchChanged { showAvailableRows() }
            if batchChanged || batch != nil { updateChecks() }
            guard owed else { return }
            RunLoop.main.perform { [weak self] in
                MainActor.assumeIsolated { self?.catchUp() }
            }
        }

        private func ids(_ start: UInt32, count: UInt32) -> [String] {
            (Int(start)..<(Int(start) + Int(count))).compactMap { hosts.row(at: $0)?.id }
        }

        private func updateChecks() {
            guard let header = table.headerView, let column = table.tableColumn(withIdentifier: .init("name")),
                  let cell = column.headerCell as? ColumnHeaderCell else { return }
            let theme = parent.theme
            cell.leading = batch == nil ? 0 : CGFloat(theme.metrics.h24)
            header.needsDisplay = true
            guard let batch else {
                selectAll.removeFromSuperview()
                return
            }
            if selectAll.superview == nil { header.addSubview(selectAll) }
            let rect = header.headerRect(ofColumn: table.column(withIdentifier: .init("name")))
            selectAll.frame = NSRect(x: rect.minX + theme.spacing(1), y: rect.midY - cell.leading / 2, width: cell.leading, height: cell.leading)
            selectAll.show(ids(0, count: hosts.snapshot.shown), model: batch, title: L("ui-select-all"), identifier: "batch-select-all")
        }

        private var fitted: [LayoutColumn] {
            var columns = parent.columns
            let scale = CGFloat(parent.theme.metrics.scale)
            let shown = Set(TableLayout.shown(columns, available: parent.width, scale: scale))
            let total = columns.filter { shown.contains($0.id) }.reduce(0) { $0 + $1.points(scale) }
            if let index = columns.firstIndex(where: { $0.id == "name" && $0.width == nil }), parent.width > total {
                columns[index].width = columns[index].def.defaultWidth + UInt32((parent.width - total) / parent.theme.spacing(1)) * 8
            }
            return columns
        }

        private var shownColumns: [NSUserInterfaceItemIdentifier] {
            table.tableColumns.filter { !$0.isHidden }.map(\.identifier)
        }

        private func layOutRows() {
            table.enumerateAvailableRowViews { rowView, _ in rowView.needsLayout = true }
        }

        func tableViewColumnDidResize(_ notification: Notification) {
            layOutRows()
        }

        func tableViewColumnDidMove(_ notification: Notification) {
            layOutRows()
        }

        private var currentShape: Shape {
            let snapshot = hosts.snapshot
            return Shape(
                columns: snapshot.columns, theme: parent.theme, sections: snapshot.sections, rows: hosts.displayCount
            )
        }

        private var displaysCurrent: Bool {
            shape == currentShape && revision == hosts.snapshot.revision
        }

        private func commit() {
            let shape = currentShape
            let revision = hosts.snapshot.revision
            let desktops = hosts.desktops().map(\.id)
            if card, !selection.isEmpty { table.deselectAll(nil) }
            guard shape != self.shape || revision != self.revision else { return }
            let held = selection, indexes = table.selectedRowIndexes
            let chosen = hosts.selected?.id
            let moved = self.shape == nil || desktops != self.desktops || chosen.map { id in !held.contains { $0.id == id } } ?? false
            if shape != self.shape {
                table.reloadData()
                parent.actions.window.hostTable.reloads += 1
            } else {
                showAvailableRows()
            }
            (self.shape, self.revision, self.desktops) = (shape, revision, desktops)
            if moved && !card {
                select(chosen.map { [$0] } ?? Set(held.map(\.id)))
            } else {
                keepSelection(held, at: indexes)
            }
            guard hosts.snapshot.revision == revision else { return }
            parent.actions.window.hostTable.onCommit?(revision)
        }

        func host(at row: Int) -> HostRow? {
            guard row >= 0, case .host(let index) = hosts.item(at: row) else { return nil }
            return hosts.row(at: index)
        }

        func resolve(_ rows: some Sequence<Int>) -> [HostRow]? {
            guard displaysCurrent else { return nil }
            let revision = hosts.snapshot.revision
            var resolved: [HostRow] = []
            for row in rows {
                guard let host = host(at: row), hosts.snapshot.revision == revision else { return nil }
                resolved.append(host)
            }
            return resolved
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            selection = resolve(table.selectedRowIndexes) ?? []
        }

        private func select(_ ids: Set<String>) {
            var (left, rows) = (ids, IndexSet())
            for row in 0..<hosts.displayCount {
                if left.isEmpty { break }
                if let id = host(at: row)?.id, left.remove(id) != nil { rows.insert(row) }
            }
            table.selectRowIndexes(rows, byExtendingSelection: false)
            selection = resolve(rows) ?? []
            if let row = rows.first { table.scrollRowToVisible(row) } else if !ids.isEmpty { hosts.selected = nil }
        }

        private func keepSelection(_ held: [HostRow], at indexes: IndexSet) {
            if let rows = resolve(indexes), rows.map(\.id) == held.map(\.id) {
                if table.selectedRowIndexes != indexes { table.selectRowIndexes(indexes, byExtendingSelection: false) }
                selection = rows
                return
            }
            table.deselectAll(nil)
            selection = []
        }

        private func isSection(_ row: Int) -> Bool {
            if case .section = hosts.item(at: row) { true } else { false }
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            hosts.displayCount
        }

        func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
            isSection(row)
        }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            let metrics = parent.theme.metrics
            return CGFloat(isSection(row) ? metrics.h28 : metrics.h32)
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            !isSection(row)
        }

        func tableView(_ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet) -> IndexSet {
            proposed.filteredIndexSet { !isSection($0) }
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let id = tableColumn?.identifier.rawValue
            let cell: NSView
            switch (hosts.item(at: row), id) {
            case (.section, _): cell = reuse(TextCell.section) { SectionCell() }
            case (.host, nil): return nil
            case (.host, "name"): cell = reuse(NameCell.reuse) { NameCell() }
            case (.host, "actions"): cell = reuse(ActionsCell.reuse) { ActionsCell() }
            case (.host, "tags"): cell = reuse(TagsCell.reuse) { TagsCell() }
            case (.host, "status"): cell = reuse(StatusCell.reuse) { StatusCell() }
            case (.host, let id?) where UsageColumn.bars.contains(id): cell = reuse(UsageCell.reuse) { UsageCell() }
            case (.host, let id?) where UsageColumn.texts.contains(id):
                cell = reuse(TextCell.usage) { TextCell(identifier: TextCell.usage) }
            case (.host, _): cell = reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
            }
            show(cell, column: id, row: row)
            return cell
        }

        func show(_ cell: NSView, column id: String?, row: Int) {
            let theme = parent.theme
            if cell is UsageCell || cell.identifier == TextCell.usage {
                return showUsage(cell, column: id, row: row)
            }
            switch hosts.item(at: row) {
            case .section(let section):
                guard let cell = cell as? SectionCell else { return }
                let title = "\(section.title)  \(section.count)"
                cell.show(
                    title, identifier: "hosts-section-\(section.group ?? "ungrouped")", collapsed: section.collapsed,
                    theme: theme
                )
                cell.onToggle = { [weak self] in self?.hosts.toggle(section: section.group) }
                cell.batch(batch, ids: batch == nil ? [] : ids(section.start, count: section.count), name: section.title, theme: theme)
            case .host(let index):
                let host = hosts.row(at: index)
                switch cell {
                case let cell as NameCell:
                    cell.show(host, theme: theme)
                    cell.stale = host.flatMap { usage[$0.id] }?.stale == true
                    cell.batch(batch, ids: host.map { [$0.id] } ?? [], name: host?.name ?? "", theme: theme)
                    if let host, DotStyle.host(host.status) == .spinner {
                        let indicator = theme.color(StatusCell.tint(host.status)).mask(Spinner()).modifier(MotionSetting())
                            .environment(parent.actions.settings).environment(parent.actions.window)
                        cell.spinner = NSHostingView(rootView: indicator)
                    } else if cell.spinner != nil {
                        cell.spinner = nil
                    }
                case let cell as ActionsCell:
                    cell.show(host, theme: theme, batch: batch != nil)
                    cell.onAction = { [weak self] in self?.run($0, host: $1, from: $2) }
                case let cell as TagsCell: cell.show(host?.tags ?? [], theme: theme)
                case let cell as StatusCell:
                    cell.show(host, theme: theme)
                case let cell as TextCell:
                    guard let id else { return }
                    if id == "expires" {
                        let expires = host?.expires ?? CostText(text: MonitorDisplay.dash, tone: .muted)
                        cell.label.alignment = .left
                        cell.show(expires.text, font: theme.font(.numeric), color: theme.nsColor(expires.tone.color), theme: theme)
                        return
                    }
                    let text = host.map { TextCell.text($0, column: id) } ?? ""
                    cell.label.lineBreakMode = id == "host" ? .byTruncatingMiddle : .byTruncatingTail
                    cell.label.alignment = id == "port" ? .right : .left
                    let font = theme.font(id == "host" ? .mono : .body)
                    cell.show(text, font: font, color: theme.nsColor(.textSecondary), theme: theme)
                default: break
                }
            }
        }

        private func showUsage(_ cell: NSView, column id: String?, row: Int) {
            let column = id ?? ""
            var host: HostRow?
            if case .host(let index) = hosts.item(at: row), UsageColumn.all.contains(column) { host = hosts.row(at: index) }
            showUsage(cell, row: host, column: column)
        }

        @discardableResult private func showUsage(_ cell: NSView, row: HostRow?, column: String) -> Bool {
            let host = row?.id
            var reading = host.flatMap { usage[$0] }
            if UsageColumn.bars.contains(column), let row { reading = UsageContent.reading(reading, of: row) }
            let title = hosts.snapshot.columns.first { $0.id == column }?.title ?? ""
            let content = UsageContent.make(reading, column: column, title: title)
            return switch cell {
            case let cell as UsageCell: cell.show(content, host: host, column: column, theme: parent.theme)
            case let cell as TextCell: cell.show(content, host: host, column: column, theme: parent.theme)
            default: false
            }
        }

        private func followUsage() {
            usage = parent.monitor.usage
            refreshUsage()
        }

        func refreshUsage() {
            let shown = table.tableColumns.contains { !$0.isHidden && UsageColumn.all.contains($0.identifier.rawValue) }
            guard shown, parent.actions.window.visible else {
                owed = true
                return
            }
            owed = false
            var changed = 0
            table.enumerateAvailableRowViews { rowView, _ in
                if let rowView = rowView as? OverviewRowView {
                    let reading = rowView.host.flatMap { usage[$0.id] }
                    rowView.show(usage: reading)
                    for case let cell as NameCell in rowView.subviews { cell.stale = reading?.stale == true }
                }
                for column in table.tableColumns.indices {
                    guard let cell = rowView.view(atColumn: column) as? NSView,
                        let bound = (cell as? UsageCell)?.bound ?? (cell as? TextCell)?.bound,
                        let row = (rowView as? OverviewRowView)?.host, row.id == bound.host,
                        showUsage(cell, row: row, column: bound.column)
                    else { continue }
                    changed += 1
                }
            }
            parent.actions.window.hostTable.onUsage?(changed)
        }

        private func catchUp() {
            if owed { followUsage() }
        }

        private func showAvailableRows() {
            table.enumerateAvailableRowViews { rowView, row in
                prepare(rowView, row: row)
                for (column, tableColumn) in table.tableColumns.enumerated() {
                    if let cell = rowView.view(atColumn: column) as? NSView { show(cell, column: tableColumn.identifier.rawValue, row: row) }
                }
            }
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(OverviewRowView.overview) { OverviewRowView() }
            prepare(view, row: row)
            return view
        }

        private func prepare(_ view: NSTableRowView, row: Int) {
            guard let view = view as? OverviewRowView else { return }
            view.theme = parent.theme
            view.host = host(at: row)
            view.checked = parent.checked.map { ids in view.host.map { ids.contains($0.id) } ?? false }
            view.show(usage: view.host.flatMap { usage[$0.id] })
        }

        private func reuse<View: NSView>(_ identifier: NSUserInterfaceItemIdentifier, make: () -> View) -> View {
            if let view = table.makeView(withIdentifier: identifier, owner: nil) as? View { return view }
            let view = make()
            view.identifier = identifier
            return view
        }

        func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
            let actions = parent.actions
            let id = tableColumn.identifier.rawValue
            Task { await actions.sort(column: id) }
        }

        func tableView(_ tableView: NSTableView, shouldReorderColumn index: Int, toColumn target: Int) -> Bool {
            let last = tableView.numberOfColumns - 1
            return index != last && target != last
        }

        func tableView(_ tableView: NSTableView, sizeToFitWidthOfColumn index: Int) -> CGFloat {
            let theme = parent.theme
            let step = theme.spacing(1)
            let column = tableView.tableColumns[index]
            let id = column.identifier.rawValue
            let scale = CGFloat(theme.metrics.scale)
            guard let definition = parent.columns.first(where: { $0.id == id })?.def else { return column.width }
            let standard = CGFloat(definition.defaultWidth) * scale
            if UsageColumn.bars.contains(id) || ["actions", "tags", "status"].contains(id) { return standard }
            var width = max(column.minWidth, column.headerCell.cellSize.width + 3 * step)
            tableView.enumerateAvailableRowViews { row, _ in
                guard let cell = row.view(atColumn: index) as? TextCell, cell.identifier != TextCell.section else { return }
                let extra = id == "name" || id == "os" ? theme.spacing(5) : 0
                width = max(width, cell.label.intrinsicContentSize.width + 2 * step + extra)
            }
            return (width / step).rounded(.up) * step
        }

        func headerChanged() {
            let scale = CGFloat(parent.theme.metrics.scale)
            guard let edit = TableLayout.edit(table, columns: fitted, scale: scale) else { return }
            let record = parent.actions.record
            Task { await record.apply(edit) }
        }

        func clickedBesideRows() {
            if card { hosts.selected = nil }
        }

        @objc func doubleClick(_ sender: Any?) {
            open(row: table.clickedRow)
        }

        func open(row: Int) {
            guard let host = resolve([row])?.first else { return }
            let actions = parent.actions
            Task { await actions.open(host.id) }
        }

        func openSelected() {
            guard let position = table.selectedRowIndexes.firstIndex(of: table.selectedRow) else { return }
            let offset = table.selectedRowIndexes.distance(from: table.selectedRowIndexes.startIndex, to: position)
            guard selection.indices.contains(offset) else { return }
            let (actions, id) = (parent.actions, selection[offset].id)
            Task { await actions.open(id) }
        }

        func deleteSelected() {
            guard !selection.isEmpty else { return }
            let (actions, rows) = (parent.actions, selection)
            Task { await actions.delete(rows) }
        }

        func copySelected() {
            if selection.count == 1 { parent.actions.copyAddress(selection[0].id) }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            fill(menu, clicked: table.clickedRow)
        }

        func fill(_ menu: NSMenu, clicked: Int) {
            parent.actions.fill(menu, rows: clicked >= 0 && !table.selectedRowIndexes.contains(clicked) ? resolve([clicked]) ?? [] : selection)
        }

        func run(_ action: HostRowAction, host: HostRow, from button: NSButton) {
            let (actions, id) = (parent.actions, host.id)
            switch action {
            case .terminal: Task { await actions.terminal(id) }
            case .files: Task { await actions.files(id) }
            case .connect, .cancel, .stop, .edit, .retry, .fingerprint:
                Task { await actions.connection(host) }
            case .more:
                guard let host = resolve([table.row(for: button)])?.first, host.id == id else { return }
                let menu = NSMenu(title: L("ui-panel-hosts"))
                actions.fill(menu, rows: [host])
                button.showActions(menu)
            }
        }
    }
}

extension HostActions {
    func entries(_ id: String) -> [MenuEntry] {
        guard let row = hosts.host(id) else { return [] }
        let menu = NSMenu()
        fill(menu, rows: [row])
        return MenuEntry.entries(menu)
    }

    func desktopEntries(_ row: HostRow) -> [MenuEntry] {
        let menu = NSMenu()
        for group in model.desktops.menu(row.id) {
            if menu.numberOfItems > 0 { menu.addItem(.separator()) }
            add(group, to: menu, rows: [row])
        }
        return MenuEntry.entries(menu)
    }

    func fill(_ menu: NSMenu, rows: [HostRow]) {
        menu.removeAllItems()
        menu.autoenablesItems = false
        if !rows.isEmpty { add(hosts.menu(ids: rows.map(\.id)), to: menu, rows: rows) }
    }

    private func add(_ items: [MenuItem], to menu: NSMenu, rows: [HostRow]) {
        for item in items {
            let (labelID, identifier) = Self.label(item.action)
            let entry = ActionItem(L(labelID), icon: hostActionIcon(action: item.action), identifier: identifier) {
                Task { await perform(item.action, rows: rows) }
            }
            entry.danger = hostActionDestructive(action: item.action)
            entry.isEnabled = item.enabled
            entry.representedObject = item.action
            if item.action == .moveToGroup {
                entry.action = nil
                entry.submenu = groupMenu(rows)
            }
            menu.addItem(entry)
        }
    }

    private func groupMenu(_ rows: [HostRow]) -> NSMenu {
        let menu = NSMenu(title: L("ui-panel-hosts"))
        menu.autoenablesItems = false
        menu.addItem(ActionItem(L("ui-group-none"), icon: .minus, identifier: "host-move-none") {
            Task { await move(rows, group: nil) }
        })
        var depth: [String: Int] = [:]
        for group in hosts.snapshot.groups {
            depth[group.id] = group.parent.flatMap { depth[$0] }.map { $0 + 1 } ?? 0
            let entry = ActionItem(group.name, icon: .folder, identifier: "host-move-\(group.id)") {
                Task { await move(rows, group: group.id) }
            }
            entry.representedObject = group.id
            entry.indentationLevel = depth[group.id] ?? 0
            menu.addItem(entry)
        }
        return menu
    }

    static func label(_ action: HostAction) -> (String, String) {
        switch action {
        case .connect: ("ui-host-action-connect", "host-action-connect")
        case .edit: ("ui-host-action-edit", "host-action-edit")
        case .duplicateConnection: ("ui-host-action-duplicate", "host-action-duplicate")
        case .favorite: ("ui-host-action-favorite", "host-action-favorite")
        case .unfavorite: ("ui-host-action-unfavorite", "host-action-unfavorite")
        case .pinToMenuBar: ("ui-host-action-pin", "host-action-pin")
        case .unpinFromMenuBar: ("ui-host-action-unpin", "host-action-unpin")
        case .routeTest: ("ui-route-open", "host-action-route")
        case .forwardToHost: ("ui-host-action-forward-to", "host-action-forward-to")
        case .monitorLatency: ("ui-host-action-monitor-latency", "host-action-monitor-latency")
        case .copyAddress: ("ui-host-action-copy-address", "host-action-copy-address")
        case .moveToGroup: ("ui-host-action-move", "host-action-move")
        case .delete: ("ui-host-action-delete", "host-action-delete")
        case .openTerminal: ("manage-terminal", "host-action-terminal")
        case .openFiles: ("desktop-open-files", "host-action-files")
        case .closePreview: ("desktop-close-preview", "host-action-close-preview")
        case .openPreview: ("desktop-open-preview", "host-action-open-preview")
        case .disconnect: ("ui-host-action-disconnect", "host-action-disconnect")
        }
    }
}

final class HostTableView: MenuTableView {
    private var coordinator: HostTable.Coordinator? {
        delegate as? HostTable.Coordinator
    }

    override func mouseDown(with event: NSEvent) {
        super.mouseDown(with: event)
        if row(at: convert(event.locationInWindow, from: nil)) < 0 { coordinator?.clickedBesideRows() }
    }

    override func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .carriageReturn?, .enter?: coordinator?.openSelected()
        case .delete?, .deleteForward?: coordinator?.deleteSelected()
        default: super.keyDown(with: event)
        }
    }

    @objc func copy(_ sender: Any?) {
        coordinator?.copySelected()
    }
}
