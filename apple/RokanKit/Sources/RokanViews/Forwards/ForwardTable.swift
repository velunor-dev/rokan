// AppKit forwards table for the filtered page and unfiltered terminal panel. Preserve selection by ID within
// each listing. Commit in common run-loop modes so updates continue during menu tracking. Refresh traffic rows
// in place to preserve scrolling and open menus. Folding a group moves only its rows, since a full reload has nothing
// to animate and drops the cell under the pointer.
//
// Capture the forward ID and intended action together. ForwardActions can reject a stale request but must never
// invert it after a status change. Compare user resizes against applied widths so fitting never becomes persistent.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct ForwardTable: NSViewRepresentable {
    let store: ForwardsStore
    let record: ColumnRecord
    let columns: [LayoutColumn]
    let theme: Theme
    let width: CGFloat
    let settings: SettingsStore
    let window: WindowState
    let actions: ForwardActions
    var listing: ForwardListing = .page
    @Environment(\.clock) private var clock
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeCoordinator() -> Coordinator {
        Coordinator(self)
    }

    func makeNSView(context: Context) -> NSScrollView {
        context.coordinator.make()
    }

    func updateNSView(_ view: NSScrollView, context: Context) {
        context.coordinator.update(self)
    }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate, ColumnHeaderOwner {
        enum Item: Equatable {
            case section(ForwardSection)
            case forward(ForwardRow)

            var id: String {
                switch self {
                case .section(let section): "section-\(section.group ?? "")"
                case .forward(let row): row.id
                }
            }
        }

        enum Sent: Equatable {
            case action(ForwardAction, String)
        }

        enum Event: Equatable {
            case committed
            case refreshed(String)
            case sent(Sent)
            case confirmed(String, Bool)
        }

        private struct Shape: Equatable {
            let columns: [ColumnDef]
            let theme: Theme
        }

        private(set) var parent: ForwardTable
        private let table = ForwardTableView()
        private var items: [Item] = []
        private var shape: Shape?
        private var collapsed: Set<String?> = []
        private var committed: (version: UInt64, listing: ForwardListing)?
        private var committing = false
        private var marked: String?
        private(set) var fitted: [LayoutColumn] = []
        private(set) var reloads = 0
        var probe: (@MainActor (Event) -> Void)?

        init(_ parent: ForwardTable) {
            self.parent = parent
        }

        var record: ColumnRecord {
            parent.record
        }

        private var store: ForwardsStore {
            parent.store
        }

        private var selection: String? {
            store.selected(in: parent.listing)
        }

        func make() -> NSScrollView {
            let scroll = OverlayScrollView()
            scroll.hasVerticalScroller = true
            scroll.hasHorizontalScroller = false
            scroll.autohidesScrollers = true
            table.headerView = ColumnHeaderView()
            table.style = .plain
            table.gridStyleMask = []
            table.intercellSpacing = .zero
            table.columnAutoresizingStyle = .noColumnAutoresizing
            table.floatsGroupRows = true
            table.dataSource = self
            table.delegate = self
            let menu = NSMenu(title: L("ui-nav-forwards"))
            menu.autoenablesItems = false
            menu.delegate = self
            table.actionSource = menu
            table.setAccessibilityIdentifier("forwards-table")
            scroll.documentView = table
            observe()
            return scroll
        }

        private func observe() {
            withObservationTracking {
                _ = store.snapshot
                _ = parent.window.forwardCopied.id
            } onChange: { [weak self] in
                RunLoop.main.perform(inModes: [.common]) {
                    MainActor.assumeIsolated {
                        self?.observe()
                        self?.commit()
                    }
                }
            }
        }

        func update(_ parent: ForwardTable) {
            self.parent = parent
            let scale = CGFloat(parent.theme.metrics.scale)
            fitted = TableLayout.fill(TableLayout.fit(parent.columns, available: parent.width, scale: scale), available: parent.width, scale: scale)
            TableLayout.apply(fitted, to: table, width: parent.width, sort: store.snapshot.sort, theme: parent.theme)
            table.setHeaderTooltips([
                "listen": "ui-tip-forward-listen", "target": "ui-tip-forward-target"
            ])
            commit()
        }

        private func commit() {
            let version = store.snapshot.listVersion
            let listing = parent.listing
            let copied = parent.window.forwardCopied.id
            guard committed?.version != version || committed?.listing != listing || marked != copied || shape?.theme != parent.theme else { return }
            committed = (version, listing)
            probe?(.committed)
            let rows = store.rows(listing)
            let items = store.sections(listing).flatMap { section in
                let shown = store.collapsed.contains(section.group) ? [] : rows[Int(section.start)..<Int(section.start + section.count)]
                return [Item.section(section)] + shown.map(Item.forward)
            }
            let shape = Shape(columns: store.snapshot.columns, theme: parent.theme)
            let collapsed = Set(store.collapsed)
            let toggled = collapsed.symmetricDifference(self.collapsed)
            let (removed, inserted) = (members(self.items, of: toggled), members(items, of: toggled))
            let old = self.items.indices.filter { !removed.contains($0) }.map { self.items[$0] }
            let kept = items.indices.filter { !inserted.contains($0) }
            let marks = copied == marked ? [] : [copied, marked]
            marked = copied
            committing = true
            defer { committing = false }
            (self.items, self.collapsed) = (items, collapsed)
            if shape != self.shape || old.map(\.id) != kept.map({ items[$0].id }) {
                self.shape = shape
                table.reloadData()
                reloads += 1
            } else {
                let changed = IndexSet(zip(kept, old).filter { row, item in items[row] != item || marks.contains(item.id) }.map(\.0))
                if removed.isEmpty && inserted.isEmpty {
                    reload(changed)
                } else {
                    let motion = Motion(tokens: parent.theme.motion, policy: parent.window.motion, reduceMotion: parent.reduceMotion)
                    table.foldRows(removing: removed, inserting: inserted, motion: motion) {
                        reload(changed)
                        for row in kept {
                            guard case .section(let section) = items[row], toggled.contains(section.group),
                                  let cell = table.view(atColumn: 0, row: row, makeIfNecessary: false) as? SectionCell else { continue }
                            show(section, in: cell, motion: motion)
                        }
                    }
                }
            }
            showSelection()
        }

        private func members(_ items: [Item], of groups: Set<String?>) -> IndexSet {
            var inside = false
            return IndexSet(items.indices.filter { row in
                guard case .section(let section) = items[row] else { return inside }
                inside = groups.contains(section.group)
                return false
            })
        }

        private func show(_ section: ForwardSection, in cell: SectionCell, motion: Motion? = nil) {
            cell.show(
                section.title, identifier: "forwards-section-\(section.group ?? "ungrouped")",
                collapsed: collapsed.contains(section.group), theme: parent.theme, motion: motion
            )
            cell.onToggle = { [weak self] in self?.store.toggle(section: section.group) }
        }

        private func reload(_ rows: IndexSet) {
            guard !rows.isEmpty else { return }
            for row in rows { probe?(.refreshed(items[row].id)) }
            table.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(integersIn: 0..<table.numberOfColumns))
        }

        private func showSelection() {
            guard let id = selection, let row = items.firstIndex(where: { $0.id == id }) else {
                if selection != nil { store.select(nil, in: parent.listing) }
                if table.selectedRow >= 0 { table.deselectAll(nil) }
                return
            }
            guard table.selectedRow != row else { return }
            table.selectRowIndexes([row], byExtendingSelection: false)
            table.scrollRowToVisible(row)
        }

        private func forward(id: String) -> ForwardRow? {
            store.rows(parent.listing).first { $0.id == id }
        }

        func forward(at row: Int) -> ForwardRow? {
            guard items.indices.contains(row), case .forward(let forward) = items[row] else { return nil }
            return forward
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            guard !committing else { return }
            let id = forward(at: table.selectedRow)?.id
            if selection != id { store.select(id, in: parent.listing) }
        }

        private func isSection(_ row: Int) -> Bool {
            if case .section = items[row] { true } else { false }
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            items.count
        }

        func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool {
            isSection(row)
        }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            tableView.rowHeight
        }

        func tableView(_ tableView: NSTableView, shouldSelectRow row: Int) -> Bool {
            !isSection(row)
        }

        func tableView(_ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet) -> IndexSet {
            proposed.filteredIndexSet { !isSection($0) }
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let theme = parent.theme
            let column = tableColumn?.identifier.rawValue
            switch (items[row], column) {
            case (.section(let section), _):
                let cell = reuse(TextCell.section) { SectionCell() }
                show(section, in: cell)
                return cell
            case (.forward, nil):
                return nil
            case (.forward(let row), "toggle"):
                let cell = reuse(ForwardToggleCell.reuse) { ForwardToggleCell() }
                cell.show(
                    ForwardSwitch(
                        id: row.id, name: row.title, on: row.state != .stopped, store: store, starting: row.state == .starting,
                        settings: parent.settings, window: parent.window
                    ) { [weak self] on in self?.perform(on ? .start : .stop, row.id) }
                )
                return cell
            case (.forward(let row), "kind"):
                let cell = reuse(ForwardKindCell.reuse) { ForwardKindCell() }
                cell.show(Self.tag(row.kind), settings: parent.settings)
                cell.setRokanTooltip(row.kind.about, theme: theme)
                return cell
            case (.forward(let row), "host"):
                let cell = reuse(ForwardHostCell.reuse) { ForwardHostCell(identifier: ForwardHostCell.reuse) }
                cell.show(row.host, connected: row.connected, theme: theme)
                return cell
            case (.forward(let row), "status"):
                let cell = reuse(ForwardStatusCell.reuse) { ForwardStatusCell() }
                cell.show(row, theme: theme)
                cell.retryAction = { [weak self] in self?.perform(.start, row.id) }
                return cell
            case (.forward(let row), "actions"):
                let cell = reuse(ForwardActionsCell.reuse) { ForwardActionsCell() }
                cell.show(row, menu: store.menu(row.id), copied: marked == row.id, theme: theme)
                cell.onAction = { [weak self] button, view in self?.press(button, id: row.id, from: view) }
                return cell
            case (.forward(let row), let id?):
                let cell = reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
                let quiet = row.state == .stopped
                switch id {
                case "name":
                    cell.show(
                        row.title, font: theme.font(.body), color: theme.nsColor(quiet ? .textSecondary : .text), theme: theme,
                        identifier: "forward-\(row.id)"
                    )
                case "listen": cell.show(row.listen, font: theme.font(.mono), color: theme.nsColor(quiet ? .textSecondary : .text), theme: theme)
                case "target": cell.show(row.target, font: theme.font(.mono), color: theme.nsColor(quiet ? .textSecondary : .text), theme: theme)
                default: cell.show("", font: theme.font(.body), color: theme.nsColor(.text), theme: theme)
                }
                return cell
            }
        }

        static func tag(_ kind: ForwardKindView) -> String {
            switch kind {
            case .local: L("ui-forward-kind-local")
            case .remote: L("ui-forward-kind-remote")
            case .dynamic: L("ui-forward-kind-dynamic")
            }
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(HostRowView.reuse) { ForwardRowView() }
            view.theme = parent.theme
            return view
        }

        private func reuse<View: NSView>(_ identifier: NSUserInterfaceItemIdentifier, make: () -> View) -> View {
            if let view = table.makeView(withIdentifier: identifier, owner: nil) as? View {
                view.stopRowMotion()
                return view
            }
            let view = make()
            view.identifier = identifier
            return view
        }

        func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
            let id = tableColumn.identifier.rawValue
            let snapshot = store.snapshot
            guard snapshot.columns.contains(where: { $0.id == id && $0.sortable }) else { return }
            let ascending = snapshot.sort.column == id ? !snapshot.sort.ascending : true
            let (store, status) = (store, parent.window.forwardsStatus)
            Task {
                let pick = status.start()
                status.finish(pick, error: await store.setSort(column: id, ascending: ascending).message)
            }
        }

        func tableView(_ tableView: NSTableView, sizeToFitWidthOfColumn index: Int) -> CGFloat {
            TableLayout.fitWidth(tableView, index: index, theme: parent.theme)
        }

        func headerChanged() {
            guard let edit = TableLayout.edit(table, columns: fitted, scale: CGFloat(parent.theme.metrics.scale)) else { return }
            let record = parent.record
            Task { await record.apply(edit) }
        }

        func perform(_ action: ForwardAction, _ id: String) {
            guard parent.actions.perform(action, id, decided: { [weak self] in self?.probe?(.confirmed(id, $0)) }) else { return }
            probe?(.sent(.action(action, id)))
        }

        private func press(_ button: ForwardActionsCell.Button, id: String, from view: NSView) {
            switch button {
            case .copy: parent.window.forwardCopied.run(id, clock: parent.clock) { perform(.copyAddress, id) }
            case .open: perform(.openInBrowser, id)
            case .edit: perform(.edit, id)
            case .more: view.showActions(menu(for: id))
            }
        }

        func toggleSelected() {
            if let id = selection, let row = forward(id: id) { perform(row.state == .stopped ? .start : .stop, id) }
        }

        func editSelected() {
            if let id = selection { perform(.edit, id) }
        }

        func deleteSelected() {
            if let id = selection { perform(.delete, id) }
        }

        func copySelected() {
            if let id = selection { perform(.copyAddress, id) }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            let clicked = table.clickedRow
            fill(menu, id: clicked >= 0 ? forward(at: clicked)?.id : selection)
        }

        func menu(for id: String) -> NSMenu {
            let menu = NSMenu(title: L("ui-nav-forwards"))
            menu.autoenablesItems = false
            fill(menu, id: id)
            return menu
        }

        private func fill(_ menu: NSMenu, id: String?) {
            parent.actions.fill(menu, id: id) { [weak self] in self?.perform($0, $1) }
        }
    }
}

extension ForwardActions {
    struct MenuPick {
        let action: ForwardAction
        let id: String
    }

    func fill(_ menu: NSMenu, id: String?, send: @escaping @MainActor (ForwardAction, String) -> Void) {
        menu.removeAllItems()
        menu.autoenablesItems = false
        guard let id else { return }
        for item in store.menu(id) {
            let (title, identifier) = Self.label(item.action)
            let entry = ActionItem(title, icon: forwardActionIcon(action: item.action), identifier: identifier) { send(item.action, id) }
            entry.danger = forwardActionDestructive(action: item.action)
            entry.isEnabled = item.enabled
            entry.representedObject = MenuPick(action: item.action, id: id)
            menu.addItem(entry)
        }
    }

    static func label(_ action: ForwardAction) -> (String, String) {
        switch action {
        case .start: (L("ui-forward-action-start"), "forward-action-start")
        case .stop: (L("ui-forward-action-stop"), "forward-action-stop")
        case .edit: (L("ui-host-action-edit"), "forward-action-edit")
        case .routeTest: (L("ui-route-open"), "forward-action-route")
        case .copyAddress: (L("ui-host-action-copy-address"), "forward-action-copy-address")
        case .openInBrowser: (L("ui-forward-action-open"), "forward-action-open")
        case .delete: (L("ui-delete"), "forward-action-delete")
        }
    }
}

final class ForwardTableView: MenuTableView {
    private var coordinator: ForwardTable.Coordinator? {
        delegate as? ForwardTable.Coordinator
    }

    override func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .carriageReturn?, .enter?: coordinator?.editSelected()
        case .delete?, .deleteForward?: coordinator?.deleteSelected()
        default:
            if event.charactersIgnoringModifiers == " " { coordinator?.toggleSelected() } else { super.keyDown(with: event) }
        }
    }

    @objc func copy(_ sender: Any?) {
        coordinator?.copySelected()
    }
}
