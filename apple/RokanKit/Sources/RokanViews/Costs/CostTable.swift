// AppKit table of the cost records. Selection, order and sections belong to the core, which keeps the selection while its
// row is hidden; the page renews the table with every snapshot. The table scrolls to a record when it becomes the selected
// one or its row is back, and not when that record moves. Folding a section moves only its rows.
// Compare user resizes against applied widths so fitting never becomes persistent. An amount is never cut and the button
// that renews never pushed out: their columns are at least as wide as their widest content, which is measured once for
// each version of the costs and font.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor final class CostWidths {
    private var measured: (version: UInt64, font: NSFont)?
    private var points: [String: CGFloat] = [:]

    func widened(_ columns: [LayoutColumn], costs: CostsSnapshot, theme: Theme) -> [LayoutColumn] {
        let font = theme.font(.numeric)
        if measured?.version != costs.version || measured?.font != font {
            measured = (costs.version, font)
            let rows = costs.sections.flatMap(\.rows)
            points = [
                "price": Self.amount(rows.map(\.price.text), font: font, theme: theme),
                "monthly": Self.amount(rows.map(\.monthly), font: font, theme: theme),
                "actions": rows.contains { $0.action == .renew } ? CostActionsCell.renewWidth(theme) : 0,
            ]
        }
        return columns.map { column in
            guard let points = points[column.id] else { return column }
            var column = column
            column.def.minWidth = max(column.def.minWidth, UInt32((points / CGFloat(theme.metrics.scale)).rounded(.up)))
            column.width = max(column.width ?? column.def.defaultWidth, column.def.minWidth)
            return column
        }
    }

    private static func amount(_ texts: [String], font: NSFont, theme: Theme) -> CGFloat {
        let sized = texts.map { ($0, ($0 as NSString).size(withAttributes: [.font: font]).width) }
        let label = NSTextField(labelWithString: sized.max { $0.1 < $1.1 }?.0 ?? "")
        label.font = font
        return label.fittingSize.width + 2 * theme.spacing(1) + theme.spacing(0)
    }
}

struct CostTable: NSViewRepresentable {
    let costs: CostsStore
    let record: ColumnRecord
    let columns: [LayoutColumn]
    let theme: Theme
    let width: CGFloat
    let window: WindowState
    let actions: CostActions
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func makeCoordinator() -> Coordinator { Coordinator(self) }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.make() }
    func updateNSView(_ view: NSScrollView, context: Context) { context.coordinator.update(self) }

    func sizeThatFits(_ proposal: ProposedViewSize, nsView: NSScrollView, context: Context) -> CGSize? {
        proposal.replacingUnspecifiedDimensions()
    }

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, NSMenuDelegate, ColumnHeaderOwner {
        enum Item: Equatable {
            case section(CostSection, title: String)
            case cost(CostRow)

            var id: String {
                switch self {
                case .section(let section, _): "section-\(section)"
                case .cost(let row): row.id
                }
            }
        }

        private var parent: CostTable
        private let table = CostTableView()
        private var items: [Item] = []
        private var collapsed: Set<CostSection> = []
        private var theme: Theme?
        private var committing = false
        private var fitted: [LayoutColumn] = []
        private var selected: String?

        init(_ parent: CostTable) {
            self.parent = parent
        }

        private var costs: CostsStore { parent.costs }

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
            table.target = self
            table.doubleAction = #selector(editClicked)
            let menu = NSMenu(title: L("ui-costs-more"))
            menu.delegate = self
            table.actionSource = menu
            table.setAccessibilityIdentifier("costs-table")
            table.setAccessibilityLabel(L("ui-nav-costs"))
            scroll.documentView = table
            return scroll
        }

        func update(_ parent: CostTable) {
            self.parent = parent
            let scale = CGFloat(parent.theme.metrics.scale)
            fitted = TableLayout.fill(TableLayout.fit(parent.columns, available: parent.width, scale: scale), available: parent.width, scale: scale)
            TableLayout.apply(fitted, to: table, width: parent.width, sort: costs.snapshot.sort, theme: parent.theme)
            for column in table.tableColumns { column.headerCell.alignment = Self.alignment(column.identifier.rawValue) }
            commit()
        }

        private static func alignment(_ column: String) -> NSTextAlignment {
            column == "price" || column == "monthly" ? .right : .left
        }

        private func commit() {
            let sections = costs.snapshot.sections
            let items = sections.flatMap { group in
                [Item.section(group.section, title: "\(group.title)  \(group.rows.count)")]
                    + (group.collapsed ? [] : group.rows.map(Item.cost))
            }
            let collapsed = Set(sections.filter(\.collapsed).map(\.section))
            let toggled = collapsed.symmetricDifference(self.collapsed)
            let (removed, inserted) = (members(self.items, of: toggled), members(items, of: toggled))
            let old = self.items.indices.filter { !removed.contains($0) }.map { self.items[$0] }
            let kept = items.indices.filter { !inserted.contains($0) }
            committing = true
            defer { committing = false }
            (self.items, self.collapsed) = (items, collapsed)
            if theme != parent.theme || old.map(\.id) != kept.map({ items[$0].id }) {
                theme = parent.theme
                table.reloadData()
            } else {
                let changed = IndexSet(zip(kept, old).filter { items[$0] != $1 }.map(\.0))
                if removed.isEmpty && inserted.isEmpty {
                    reload(changed)
                } else {
                    let motion = Motion(tokens: parent.theme.motion, policy: parent.window.motion, reduceMotion: parent.reduceMotion)
                    table.foldRows(removing: removed, inserting: inserted, motion: motion) {
                        reload(changed)
                        for row in kept {
                            guard case .section(let section, let title) = items[row], toggled.contains(section),
                                  let cell = table.view(atColumn: 0, row: row, makeIfNecessary: false) as? SectionCell else { continue }
                            show(section, title: title, in: cell, motion: motion)
                        }
                    }
                }
            }
            showSelection()
        }

        private func members(_ items: [Item], of sections: Set<CostSection>) -> IndexSet {
            var inside = false
            return IndexSet(items.indices.filter { row in
                guard case .section(let section, _) = items[row] else { return inside }
                inside = sections.contains(section)
                return false
            })
        }

        private func show(_ section: CostSection, title: String, in cell: SectionCell, motion: Motion? = nil) {
            cell.show(title, identifier: "costs-section-\(section)", collapsed: collapsed.contains(section), theme: parent.theme, motion: motion)
            cell.onToggle = { [weak self] in self?.costs.update { $0.toggle(section: section) } }
        }

        private func reload(_ rows: IndexSet) {
            table.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(integersIn: 0..<table.numberOfColumns))
        }

        private func showSelection() {
            guard let id = costs.snapshot.detail?.id, let row = items.firstIndex(where: { $0.id == id }) else {
                selected = nil
                if table.selectedRow >= 0 { table.deselectAll(nil) }
                return
            }
            let moved = id == selected
            selected = id
            guard table.selectedRow != row else { return }
            table.selectRowIndexes([row], byExtendingSelection: false)
            if !moved { table.scrollRowToVisible(row) }
        }

        private func cost(at row: Int) -> CostRow? {
            guard items.indices.contains(row), case .cost(let cost) = items[row] else { return nil }
            return cost
        }

        private func select(_ id: String?) {
            if costs.snapshot.detail?.id != id { costs.update { $0.select(id: id) } }
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            if !committing { select(cost(at: table.selectedRow)?.id) }
        }

        func numberOfRows(in tableView: NSTableView) -> Int { items.count }

        func tableView(_ tableView: NSTableView, isGroupRow row: Int) -> Bool { cost(at: row) == nil }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            cost(at: row) == nil ? CGFloat(parent.theme.metrics.h28) : tableView.rowHeight
        }

        func tableView(_ tableView: NSTableView, selectionIndexesForProposedSelection proposed: IndexSet) -> IndexSet {
            proposed.filteredIndexSet { cost(at: $0) != nil }
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            let theme = parent.theme
            switch items[row] {
            case .section(let section, let title):
                let cell = reuse(TextCell.section) { SectionCell() }
                show(section, title: title, in: cell)
                return cell
            case .cost(let cost):
                switch tableColumn?.identifier.rawValue {
                case nil: return nil
                case "name":
                    let cell = reuse(CostNameCell.reuse) { CostNameCell(identifier: CostNameCell.reuse) }
                    cell.show(cost, theme: theme)
                    return cell
                case "actions":
                    let cell = reuse(CostActionsCell.reuse) { CostActionsCell() }
                    cell.show(cost, theme: theme)
                    cell.onAction = { [weak self] in self?.press($0, cost, from: $1) }
                    return cell
                case let column?:
                    let cell = reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
                    let text = Self.text(cost, column: column)
                    cell.show(text.text, font: theme.font(.numeric), color: theme.nsColor(text.tone.color), theme: theme)
                    cell.label.alignment = Self.alignment(column)
                    return cell
                }
            }
        }

        static func text(_ cost: CostRow, column: String) -> CostText {
            switch column {
            case "vendor": CostText(text: cost.vendor, tone: .muted)
            case "price": cost.price
            case "monthly": CostText(text: cost.monthly, tone: .muted)
            case "due": cost.due
            case "left": cost.left
            default: CostText(text: cost.renewal, tone: .muted)
            }
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(CostRowView.cost) { CostRowView() }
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
            guard costs.snapshot.columns.contains(where: { $0.id == id && $0.sortable }) else { return }
            let sort = costs.snapshot.sort
            costs.update { $0.setSort(column: id, ascending: sort?.column == id ? sort?.ascending == false : true) }
        }

        func tableView(_ tableView: NSTableView, sizeToFitWidthOfColumn index: Int) -> CGFloat {
            TableLayout.fitWidth(tableView, index: index, theme: parent.theme)
        }

        func headerChanged() {
            guard let edit = TableLayout.edit(table, columns: fitted, scale: CGFloat(parent.theme.metrics.scale)) else { return }
            let record = parent.record
            Task { await record.apply(edit) }
        }

        private func press(_ button: CostActionsCell.Button, _ cost: CostRow, from view: NSView) {
            switch button {
            case .action(let action): parent.actions.perform(action, cost.id)
            case .edit: parent.actions.edit(cost.id)
            case .more:
                let menu = NSMenu(title: L("ui-costs-more"))
                fill(menu, cost)
                view.showActions(menu)
            }
        }

        @objc private func editClicked() {
            if let id = cost(at: table.clickedRow)?.id { parent.actions.edit(id) }
        }

        func editSelected() {
            if let id = cost(at: table.selectedRow)?.id { parent.actions.edit(id) }
        }

        func deleteSelected() {
            if let id = cost(at: table.selectedRow)?.id { parent.actions.delete(id) }
        }

        func menuNeedsUpdate(_ menu: NSMenu) {
            menu.removeAllItems()
            if let cost = cost(at: table.clickedRow >= 0 ? table.clickedRow : table.selectedRow) { fill(menu, cost) }
        }

        private func fill(_ menu: NSMenu, _ cost: CostRow) {
            select(cost.id)
            parent.actions.fill(menu, id: cost.id, actions: cost.actions)
        }
    }
}

final class CostTableView: MenuTableView {
    private var coordinator: CostTable.Coordinator? { delegate as? CostTable.Coordinator }

    override func keyDown(with event: NSEvent) {
        switch event.specialKey {
        case .carriageReturn?, .enter?: coordinator?.editSelected()
        case .delete?, .deleteForward?: coordinator?.deleteSelected()
        default: super.keyDown(with: event)
        }
    }
}
