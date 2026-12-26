// AppKit transfer table shared by the page and terminal panel. Each listing has its own columns and sort.
// Section runs translate table rows to offsets in the committed list. Filtering must clear only the table's
// selection so the store can restore it by ID. Rate history and average are inspector-only and must not
// invalidate cells when a sample arrives without a change to the displayed speed.
//
// Folding a group moves only its rows. The rows and sections of the list stay the same, so refresh the cells first.
//
// Commit in common run-loop modes during menu tracking and refresh progress in place. Let AppKit record the
// clicked row before building a menu. Derive primary actions from displayed rows and let TransferActions
// reject requests that have since become unavailable.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

final class TransferPathCell: TextCell {
    static let reuse = NSUserInterfaceItemIdentifier("transfer-path")
    var path = "" {
        didSet {
            label.setAccessibilityValue(path)
            needsLayout = true
        }
    }

    static func abbreviated(_ path: String, fits: (String) -> Bool) -> String {
        if fits(path) { return path }
        let parts = path.split(separator: "/")
        guard parts.count > 2 else { return path }
        let root = path.hasPrefix("/") ? "/" : ""
        let slash = path.hasSuffix("/") ? "/" : ""
        let suffix = "…/" + parts.suffix(2).joined(separator: "/") + slash
        let prefix = root + parts[0] + "/"
        if parts.count > 3 && fits(prefix + suffix) { return prefix + suffix }
        if root.isEmpty { return path }
        if fits(root + suffix) { return root + suffix }
        let folder = root + "…/" + parts[parts.count - 1] + slash
        return fits(folder) ? folder : path
    }

    override func layout() {
        super.layout()
        label.lineBreakMode = .byTruncatingMiddle
        let text = Self.abbreviated(path) {
            ($0 as NSString).size(withAttributes: [.font: label.font!]).width <= label.bounds.width
        }
        if text != label.stringValue { label.stringValue = text }
    }
}

struct TransferTable: NSViewRepresentable {
    let store: TransfersStore
    let list: TransferList
    let record: ColumnRecord
    let columns: [LayoutColumn]
    let theme: Theme
    let width: CGFloat
    let actions: TransferActions

    @MainActor static func record(_ list: TransferList, store: TransfersStore, settings: SettingsStore, status: PickStatus) -> ColumnRecord {
        ColumnRecord(table: list == .page ? "transfers" : "transfers-panel", defs: store.snapshot.columns, settings: settings, status: status)
    }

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

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, ColumnHeaderOwner {
        private struct Run: Equatable {
            let section: TransferSection
            let header: Int
            let offset: Int
            let count: Int
        }

        enum Event: Equatable {
            case refreshed(String)
        }

        private struct Shape: Equatable {
            let columns: [ColumnDef]
            let theme: Theme
            let order: UInt64
            let sections: [TransferSection]
        }

        private(set) var parent: TransferTable
        private let scroll = OverlayScrollView()
        private let table = TransferTableView()
        private var pages: PagedRows<TransferRow>
        private var shape: Shape?
        private var runs: [Run] = []
        private var sort: SortState?
        private var committing = false
        private var fitted: [LayoutColumn] = []
        private(set) var reloads = 0
        var probe: (@MainActor (Event) -> Void)?

        init(_ parent: TransferTable) {
            self.parent = parent
            pages = parent.store.pages(parent.list)
        }

        var record: ColumnRecord {
            parent.record
        }

        private var store: TransfersStore {
            parent.store
        }

        func make() -> NSScrollView {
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
            table.doubleAction = #selector(doubleClick(_:))
            table.setAccessibilityIdentifier(parent.list == .page ? "transfers-table" : "transfers-panel-table")
            scroll.documentView = table
            observe()
            return scroll
        }

        private func observe() {
            withObservationTracking {
                _ = store.snapshot
            } onChange: { [weak self] in
                RunLoop.main.perform(inModes: [.common]) {
                    MainActor.assumeIsolated {
                        self?.observe()
                        self?.commit()
                    }
                }
            }
        }

        func update(_ parent: TransferTable) {
            self.parent = parent
            let scale = CGFloat(parent.theme.metrics.scale)
            fitted = TableLayout.fill(TableLayout.fit(parent.columns, available: parent.width, scale: scale), available: parent.width, scale: scale)
            layout()
            commit()
        }

        private func layout() {
            sort = store.view(parent.list).sort
            TableLayout.apply(fitted, to: table, width: parent.width, sort: sort, theme: parent.theme)
            if let direction = table.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("direction")) {
                direction.setHeaderTooltip(direction.title)
                direction.title = ""
            }
        }

        private func commit() {
            let view = store.view(parent.list)
            let next = store.pages(parent.list)
            var runs: [Run] = []
            var offset = 0
            var header = 0
            var selected: Int?
            for section in view.sections {
                let count = store.collapsed.contains(section.group) ? 0 : Int(section.count)
                runs.append(Run(section: section, header: header, offset: offset, count: count))
                if let index = view.selectedIndex, (offset..<(offset + count)).contains(Int(index)) {
                    selected = header + 1 + Int(index) - offset
                }
                offset += Int(section.count)
                header += 1 + count
            }
            let shape = Shape(columns: store.snapshot.columns, theme: parent.theme, order: view.orderVersion, sections: view.sections)
            committing = true
            defer { committing = false }
            if view.sort != sort { layout() }
            if shape != self.shape {
                (pages, self.shape, self.runs) = (next, shape, runs)
                let clip = scroll.contentView
                let origin = clip.bounds.origin
                table.reloadData()
                reloads += 1
                clip.scroll(to: clip.constrainBoundsRect(NSRect(origin: origin, size: clip.bounds.size)).origin)
                scroll.reflectScrolledClipView(clip)
            } else {
                if pages !== next {
                    let visible = table.rows(in: table.visibleRect)
                    let changed = IndexSet((visible.location..<NSMaxRange(visible)).filter {
                        transfer(at: $0) != transfer(at: $0, in: next)
                    })
                    pages = next
                    reload(changed)
                }
                if runs != self.runs { fold(to: runs) }
            }
            if let selected {
                if table.selectedRow != selected { table.selectRowIndexes([selected], byExtendingSelection: false) }
            } else if table.selectedRow >= 0 {
                table.deselectAll(nil)
            }
        }

        private func fold(to runs: [Run]) {
            let toggled = zip(self.runs, runs).filter { $0.count != $1.count }
            let rows = { (runs: [Run]) in
                runs.reduce(into: IndexSet()) { $0.insert(integersIn: ($1.header + 1)..<($1.header + 1 + $1.count)) }
            }
            let motion = table.actionMotion ?? Motion(tokens: parent.theme.motion, policy: .hidden, reduceMotion: true)
            self.runs = runs
            table.foldRows(removing: rows(toggled.map(\.0)), inserting: rows(toggled.map(\.1)), motion: motion) {
                for (_, run) in toggled {
                    guard let cell = table.view(atColumn: 0, row: run.header, makeIfNecessary: false) as? SectionCell else { continue }
                    show(run.section, in: cell, motion: motion)
                }
            }
        }

        private func show(_ section: TransferSection, in cell: SectionCell, motion: Motion? = nil) {
            cell.show(
                "\(section.title) \(section.count)", identifier: "transfers-section-\(Self.name(section.group))",
                collapsed: store.collapsed.contains(section.group), theme: parent.theme, motion: motion
            )
            cell.onToggle = { [weak self] in self?.store.toggle(section.group) }
        }

        private func reload(_ rows: IndexSet) {
            guard !rows.isEmpty else { return }
            for row in rows {
                let transfer = transfer(at: row)
                if let transfer { probe?(.refreshed(transfer.id)) }
                let view = table.rowView(atRow: row, makeIfNecessary: false) as? TransferRowView
                view?.percent = transfer.flatMap(TransferProgressCell.progress)
            }
            table.reloadData(forRowIndexes: rows, columnIndexes: IndexSet(integersIn: 0..<table.numberOfColumns))
        }

        private func run(at row: Int) -> Run? {
            runs.last { $0.header <= row && row <= $0.header + $0.count }
        }

        func transfer(at row: Int, in source: PagedRows<TransferRow>? = nil) -> TransferRow? {
            guard let run = run(at: row), row > run.header,
                  var transfer = (source ?? pages).row(at: run.offset + row - run.header - 1) else { return nil }
            transfer.rates = []
            transfer.average = ""
            return transfer
        }

        private func current(at row: Int) -> TransferRow? {
            guard let id = transfer(at: row)?.id else { return nil }
            return store.row(id)
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            guard !committing else { return }
            let id = transfer(at: table.selectedRow)?.id
            if store.selection != id { store.selection = id }
        }

        private func isSection(_ row: Int) -> Bool {
            run(at: row)?.header == row
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            guard let last = runs.last else { return 0 }
            return last.header + 1 + last.count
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
            if let run = run(at: row), run.header == row {
                let cell = reuse(TextCell.section) { SectionCell() }
                show(run.section, in: cell)
                return cell
            }
            guard let transfer = transfer(at: row), let id = tableColumn?.identifier.rawValue else { return nil }
            switch id {
            case "direction":
                let cell = reuse(TransferDirectionCell.reuse) { TransferDirectionCell() }
                cell.show(transfer.direction, theme: theme)
                return cell
            case "progress":
                let cell = reuse(TransferProgressCell.reuse) { TransferProgressCell() }
                cell.show(transfer, theme: theme)
                return cell
            case "actions":
                let cell = reuse(TransferActionsCell.reuse) { TransferActionsCell() }
                cell.show(transfer, theme: theme)
                cell.onAction = { [weak self] action, row in self?.parent.actions.perform(action, row: row) }
                return cell
            case "from", "to":
                let cell = reuse(TransferPathCell.reuse) { TransferPathCell(identifier: TransferPathCell.reuse) }
                cell.path = (id == "from") == (transfer.direction == .download) ? transfer.from : transfer.to
                cell.show(cell.path, font: theme.font(.mono), color: theme.nsColor(.textSecondary), theme: theme)
                return cell
            default:
                let cell = reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
                cell.label.lineBreakMode = id == "name" ? .byTruncatingMiddle : .byTruncatingTail
                cell.textField?.alignment = id == "size" || id == "speed" ? .right : .left
                let (body, mono) = (theme.font(.body), theme.font(.mono))
                let secondary = theme.nsColor(.textSecondary)
                switch id {
                case "name":
                    cell.show(transfer.name, font: body, color: theme.nsColor(.text), theme: theme, identifier: "transfer-\(transfer.id)")
                case "host": cell.show(transfer.host, font: body, color: secondary, theme: theme)
                case "size": cell.show(transfer.size, font: mono, color: secondary, theme: theme)
                case "speed": cell.show(transfer.speed, font: mono, color: secondary, theme: theme)
                default: cell.show("", font: body, color: secondary, theme: theme)
                }
                return cell
            }
        }

        nonisolated static func name(_ group: TransferGroup) -> String {
            switch group {
            case .running: "running"
            case .queued: "queued"
            case .paused: "paused"
            case .failed: "failed"
            case .done: "done"
            }
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(HostRowView.reuse) { TransferRowView() }
            view.percent = transfer(at: row).flatMap(TransferProgressCell.progress)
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
            guard store.snapshot.columns.contains(where: { $0.id == id && $0.sortable }) else { return }
            let next = nextTransferSort(current: store.view(parent.list).sort, column: id)
            let (store, list, status) = (store, parent.list, parent.actions.status)
            Task {
                let pick = status.start()
                status.finish(pick, error: await store.setSort(list, column: next?.column, ascending: next?.ascending ?? true).message)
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

        func performPrimary() {
            guard let row = transfer(at: table.selectedRow), let action = row.primary else { return }
            parent.actions.perform(action, row: row.id)
        }

        func collapseSelected() {
            guard let run = run(at: table.selectedRow), run.header != table.selectedRow else { return }
            store.toggle(run.section.group)
        }

        func expandAll() {
            store.expand()
        }

        func removeSelected() {
            guard let row = current(at: table.selectedRow) else { return }
            parent.actions.perform(.remove, row: row.id)
        }

        @objc func doubleClick(_ sender: Any?) {
            doubleClicked(row: table.clickedRow)
        }

        func doubleClicked(row: Int) {
            guard let transfer = transfer(at: row), transfer.primary == .reveal else { return }
            parent.actions.perform(.reveal, row: transfer.id)
        }

        func menu(clicked row: Int) -> NSMenu? {
            guard let transfer = current(at: row) else { return nil }
            table.selectRowIndexes([row], byExtendingSelection: false)
            return parent.actions.menu(for: transfer)
        }
    }
}

final class TransferTableView: MenuTableView {
    private var coordinator: TransferTable.Coordinator? {
        delegate as? TransferTable.Coordinator
    }

    override func keyDown(with event: NSEvent) {
        switch (event.specialKey, event.modifierFlags.contains(.command)) {
        case (.carriageReturn?, false), (.enter?, false): coordinator?.performPrimary()
        case (.delete?, true): coordinator?.removeSelected()
        case (.leftArrow?, false): coordinator?.collapseSelected()
        case (.rightArrow?, false): coordinator?.expandAll()
        default: super.keyDown(with: event)
        }
    }

    override func contextItems(for event: NSEvent) -> NSMenu? {
        _ = super.contextItems(for: event)
        return coordinator?.menu(clicked: row(at: convert(event.locationInWindow, from: nil)))
    }
}
