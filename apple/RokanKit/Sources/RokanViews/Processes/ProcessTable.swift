// AppKit process table. Use one committed display order for drawing, selection, hit testing and menus. Ignore
// selection callbacks during a commit and keep committing in common modes while menus track. Expose Show Menu
// on the row for accessibility. Commands may contain passwords, so keep them out of copy actions.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

final class ProcessUsageCell: TextCell {
    static let reuse = NSUserInterfaceItemIdentifier("process-usage")
    typealias Fill = (fraction: CGFloat, color: NSColor, height: CGFloat, radius: CGFloat)
    private var fill: Fill?

    static func bar(_ permille: UInt32?, _ level: MonitorLevel) -> (fraction: CGFloat, color: ThemeColorName)? {
        guard let permille else { return nil }
        return (min(CGFloat(permille) / 1000, 1), level == .normal ? .data : MonitorDisplay.color(level))
    }

    static func fill(_ permille: UInt32?, _ level: MonitorLevel, theme: Theme) -> Fill? {
        bar(permille, level).map {
            ($0.fraction, theme.nsColor($0.color).withAlphaComponent(0.24), CGFloat(theme.metrics.h20), CGFloat(theme.metrics.radiusBar))
        }
    }

    func update(_ permille: UInt32?, _ level: MonitorLevel, theme: Theme) {
        fill = Self.fill(permille, level, theme: theme)
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        super.draw(dirtyRect)
        guard let fill else { return }
        let rect = NSRect(x: 0, y: bounds.midY - fill.height / 2, width: bounds.width * fill.fraction, height: fill.height)
        fill.color.setFill()
        NSBezierPath(roundedRect: rect, xRadius: fill.radius, yRadius: fill.radius).fill()
    }
}

struct ProcessTable: NSViewRepresentable {
    let store: ProcessesStore
    let record: ColumnRecord
    let columns: [LayoutColumn]
    let theme: Theme
    let width: CGFloat
    let actions: ProcessActions
    let owner: String

    @MainActor static func record(store: ProcessesStore, settings: SettingsStore, status: PickStatus) -> ColumnRecord {
        ColumnRecord(table: "processes", defs: store.snapshot.columns, settings: settings, status: status)
    }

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

    @MainActor final class Coordinator: NSObject, NSTableViewDataSource, NSTableViewDelegate, ColumnHeaderOwner {
        enum Event: Equatable {
            case refreshed(String)
        }

        private struct Shape: Equatable {
            let columns: [ColumnDef]
            let theme: Theme
            let order: UInt64
        }

        private static let numeric: Set<String> = ["pid", "cpu", "memory", "threads"]

        private(set) var parent: ProcessTable
        private let scroll = OverlayScrollView()
        private let table = ProcessTableView()
        private(set) var rows: ProcessRows
        private var shape: Shape?
        private var sort: SortState?
        private var committing = false
        private var fitted: [LayoutColumn] = []
        private(set) var reloads = 0
        var probe: (@MainActor (Event) -> Void)?

        init(_ parent: ProcessTable) {
            self.parent = parent
            rows = parent.store.rows
        }

        var record: ColumnRecord {
            parent.record
        }

        private var store: ProcessesStore {
            parent.store
        }

        func make() -> NSScrollView {
            scroll.hasVerticalScroller = true
            scroll.hasHorizontalScroller = true
            scroll.autohidesScrollers = true
            table.headerView = ColumnHeaderView()
            table.style = .plain
            table.gridStyleMask = []
            table.intercellSpacing = .zero
            table.columnAutoresizingStyle = .noColumnAutoresizing
            table.dataSource = self
            table.delegate = self
            table.setAccessibilityIdentifier("processes-table")
            scroll.documentView = table
            observe()
            return scroll
        }

        private func observe() {
            withObservationTracking {
                _ = store.snapshot
                _ = store.rows
                _ = store.selection
            } onChange: { [weak self] in
                RunLoop.main.perform(inModes: [.common]) {
                    MainActor.assumeIsolated {
                        self?.observe()
                        self?.commit()
                    }
                }
            }
        }

        func update(_ parent: ProcessTable) {
            self.parent = parent
            fitted = TableLayout.fit(parent.columns, available: parent.width, scale: CGFloat(parent.theme.metrics.scale))
            layout()
            commit()
        }

        private func layout() {
            sort = store.snapshot.sort
            TableLayout.apply(fitted, to: table, width: parent.width, sort: sort, theme: parent.theme)
        table.setHeaderTooltips([
            "pid": "ui-tip-col-pid", "threads": "ui-tip-col-threads",
            "state": "ui-tip-col-state", "command": "ui-tip-col-command"
        ])
        }

        private func commit() {
            let rows = store.rows
            let shape = Shape(columns: store.snapshot.columns, theme: parent.theme, order: store.snapshot.orderVersion)
            #if canImport(RokanMock)
            WindowState.processCommits += 1
            #endif
            committing = true
            defer { committing = false }
            if store.snapshot.sort != sort { layout() }
            if shape != self.shape {
                (self.rows, self.shape) = (rows, shape)
                let clip = scroll.contentView
                let origin = clip.bounds.origin
                table.reloadData()
                reloads += 1
                clip.scroll(to: clip.constrainBoundsRect(NSRect(origin: origin, size: clip.bounds.size)).origin)
                scroll.reflectScrolledClipView(clip)
            } else if self.rows !== rows {
                let visible = table.rows(in: table.visibleRect)
                let changed = IndexSet((visible.location..<NSMaxRange(visible)).filter { rows.row(at: $0) != self.rows.row(at: $0) })
                self.rows = rows
                reload(changed)
            }
            showSelection()
        }

        private func reload(_ changed: IndexSet) {
            guard !changed.isEmpty else { return }
            for index in changed { if let row = row(at: index) { probe?(.refreshed(row.id)) } }
            table.reloadData(forRowIndexes: changed, columnIndexes: IndexSet(integersIn: 0..<table.numberOfColumns))
        }

        private func showSelection() {
            guard let index = store.snapshot.selectedIndex else {
                if table.selectedRow >= 0 { table.deselectAll(nil) }
                return
            }
            let row = Int(index)
            if table.selectedRow != row { table.selectRowIndexes([row], byExtendingSelection: false) }
        }

        func row(at index: Int) -> ProcessRow? {
            rows.row(at: index)
        }

        func clearSelection() {
            store.selection = nil
        }

        func tableViewSelectionDidChange(_ notification: Notification) {
            guard !committing else { return }
            let id = row(at: table.selectedRow)?.id
            if store.selection != id { store.selection = id }
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            rows.count
        }

        func tableView(_ tableView: NSTableView, heightOfRow row: Int) -> CGFloat {
            tableView.rowHeight
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            guard let id = tableColumn?.identifier.rawValue else { return nil }
            guard let process = rows.row(at: row) else { return nil }
            let theme = parent.theme
            let cell: TextCell
            if id == "cpu" || id == "memory" {
                let usage = reuse(ProcessUsageCell.reuse) { ProcessUsageCell(identifier: ProcessUsageCell.reuse) }
                if id == "cpu" {
                    usage.update(process.cpuPermille, process.cpuLevel, theme: theme)
                } else {
                    usage.update(process.memoryPermille.map(UInt32.init), process.memoryLevel, theme: theme)
                }
                cell = usage
            } else {
                cell = reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
            }
            let body = theme.font(.body)
            let digits = theme.font(.numeric)
            let (text, secondary) = (theme.nsColor(.text), theme.nsColor(.textSecondary))
            switch id {
            case "name": cell.show(process.name, font: body, color: text, theme: theme, identifier: "process-\(process.id)")
            case "pid": cell.show(String(process.pid), font: digits, color: secondary, theme: theme)
            case "user": cell.show(process.user, font: body, color: secondary, theme: theme)
            case "cpu": cell.show(process.cpu.isEmpty ? MonitorDisplay.dash : process.cpu, font: digits, color: text, theme: theme)
            case "memory": cell.show(process.memory, font: digits, color: secondary, theme: theme)
            case "threads": cell.show(process.threads, font: digits, color: secondary, theme: theme)
            case "state": cell.show(process.state, font: body, color: secondary, theme: theme)
            case "command": cell.show(process.command, font: theme.font(.mono), color: secondary, theme: theme)
            default: cell.show("", font: body, color: secondary, theme: theme)
            }
            cell.label.alignment = Self.numeric.contains(id) ? .right : .natural
            return cell
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(ProcessRowView.reuse) { ProcessRowView() }
            view.theme = parent.theme
            return view
        }

        private func reuse<View: NSView>(_ identifier: NSUserInterfaceItemIdentifier, make: () -> View) -> View {
            if let view = table.makeView(withIdentifier: identifier, owner: nil) as? View { return view }
            let view = make()
            view.identifier = identifier
            return view
        }

        func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
            let id = tableColumn.identifier.rawValue
            let snapshot = store.snapshot
            guard snapshot.columns.contains(where: { $0.id == id && $0.sortable }) else { return }
            let ascending = snapshot.sort.column == id ? !snapshot.sort.ascending : true
            let (store, status) = (store, parent.actions.window.processesStatus)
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

        func menu(clicked index: Int) -> NSMenu? {
            guard let process = row(at: index) else { return nil }
            table.selectRowIndexes([index], byExtendingSelection: false)
            return parent.actions.menu(for: process.id, owner: parent.owner)
        }
    }
}

final class ProcessTableView: MenuTableView {
    private var coordinator: ProcessTable.Coordinator? {
        delegate as? ProcessTable.Coordinator
    }

    override func keyDown(with event: NSEvent) {
        guard event.keyCode == 53 else { return super.keyDown(with: event) }
        coordinator?.clearSelection()
    }

    override func mouseDown(with event: NSEvent) {
        let row = row(at: convert(event.locationInWindow, from: nil))
        guard clearProcessSelection(row: row >= 0, selected: row >= 0 && isRowSelected(row), modified: event.modifierFlags.contains(.command)) else { return super.mouseDown(with: event) }
        coordinator?.clearSelection()
    }

    override func contextItems(for event: NSEvent) -> NSMenu? {
        _ = super.contextItems(for: event)
        return coordinator?.menu(clicked: row(at: convert(event.locationInWindow, from: nil)))
    }

    func showMenu(of rowView: NSTableRowView) -> Bool {
        guard let menu = coordinator?.menu(clicked: row(for: rowView)) else { return false }
        rowView.showActions(menu)
        return true
    }
}

final class ProcessRowView: HostRowView {
    override func accessibilityPerformShowMenu() -> Bool {
        (superview as? ProcessTableView)?.showMenu(of: self) ?? false
    }
}
