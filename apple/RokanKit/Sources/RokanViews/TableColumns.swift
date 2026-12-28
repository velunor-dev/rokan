// Shared AppKit table layout and column persistence. Store widths at 100% UI scale. Automatic fitting must
// preserve priority-zero and explicitly enabled columns without changing the record. Account for AppKit rounding
// when filling spare space. Rust merges each edit with the latest record. A minimum that rises above the width of its column
// widens the column and not its cells, so the width goes first.
//
// Keep Swift theme state on the header view. NSCell copies its storage bitwise and can over-release Swift values.
// The cell answers the "show menu" action of VoiceOver for its column and has no controlView then, so it holds its header
// by an unmanaged reference, which a bitwise copy leaves intact.
// The action asks for the settings at the middle of the header, as the splitter of a sidebar covers its edge.
// Keep the table's indicator image set even with a custom chevron because it identifies the sorted column.
import AppKit
import RokanCore
import RokanKit

struct LayoutColumn: Equatable {
    var def: ColumnDef
    var visible: Bool
    var userSet: Bool
    var width: UInt32?

    var id: String {
        def.id
    }

    func points(_ scale: CGFloat) -> CGFloat {
        CGFloat(width ?? def.defaultWidth) * scale
    }
}

enum TableLayout {
    static func merge(_ defs: [ColumnDef], _ states: [ColumnState]) -> [LayoutColumn] {
        mergedColumns(defs: defs, stored: states).compactMap { state in
            guard let def = defs.first(where: { $0.id == state.id }) else { return nil }
            return LayoutColumn(def: def, visible: state.visible, userSet: state.userSet, width: state.width)
        }
    }

    static func shown(_ columns: [LayoutColumn], available: CGFloat, scale: CGFloat) -> [String] {
        var shown = columns.filter(\.visible)
        var total = shown.reduce(0) { $0 + $1.points(scale) }
        let hideable = shown.enumerated()
            .filter { !$0.element.userSet && $0.element.def.priority > 0 }
            .sorted { ($0.element.def.priority, -$0.offset) < ($1.element.def.priority, -$1.offset) }
        for (_, column) in hideable where total > available {
            total -= column.points(scale)
            shown.removeAll { $0.id == column.id }
        }
        return shown.map(\.id)
    }

    static func fit(_ columns: [LayoutColumn], available: CGFloat, scale: CGFloat) -> [LayoutColumn] {
        let shown = Set(shown(columns, available: available, scale: scale))
        let kept = columns.filter { shown.contains($0.id) }
        let excess = kept.reduce(0) { $0 + $1.points(scale) } - available
        let slack = kept.reduce(0) { $0 + $1.points(scale) - CGFloat($1.def.minWidth) * scale }
        guard excess > 0, slack > 0 else { return columns }
        let share = min(1, excess / slack)
        return columns.map { column in
            guard shown.contains(column.id) else { return column }
            let points = column.points(scale) - (column.points(scale) - CGFloat(column.def.minWidth) * scale) * share
            var fitted = column
            fitted.width = max(column.def.minWidth, UInt32((points / scale).rounded(.down)))
            return fitted
        }
    }

    static func fill(_ columns: [LayoutColumn], available: CGFloat, scale: CGFloat) -> [LayoutColumn] {
        let shown = Set(shown(columns, available: available, scale: scale))
        let room = available - columns.filter { shown.contains($0.id) }.reduce(0) { $0 + $1.points(scale).rounded(.up) }
        guard room >= scale else { return columns }
        return columns.map { column in
            guard column.id == "name" else { return column }
            var filled = column
            filled.width = (column.width ?? column.def.defaultWidth) + UInt32((room / scale).rounded(.down))
            return filled
        }
    }

    static func minWidth(_ columns: [LayoutColumn], available: CGFloat, scale: CGFloat) -> CGFloat {
        let shown = Set(shown(columns, available: available, scale: scale))
        return columns.filter { shown.contains($0.id) }.reduce(0) { $0 + CGFloat($1.def.minWidth) * scale }
    }

    @MainActor static func apply(
        _ columns: [LayoutColumn], to table: NSTableView, width: CGFloat, sort: SortState?, theme: Theme
    ) {
        let scale = CGFloat(theme.metrics.scale)
        let headerHeight = CGFloat(theme.metrics.h28)
        table.rowHeight = CGFloat(theme.metrics.h32)
        table.backgroundColor = theme.nsColor(.background)
        table.enclosingScrollView?.styleOverlayScrollers(theme)
        table.enclosingScrollView?.backgroundColor = theme.nsColor(.background)
        if let header = table.headerView, header.frame.height != headerHeight {
            header.frame.size.height = headerHeight
            table.enclosingScrollView?.tile()
        }
        (table.headerView as? ColumnHeaderView)?.theme = theme
        let shown = Set(shown(columns, available: width, scale: scale))
        for (index, column) in columns.enumerated() {
            let identifier = NSUserInterfaceItemIdentifier(column.id)
            let tableColumn = table.tableColumn(withIdentifier: identifier) ?? {
                let added = NSTableColumn(identifier: identifier)
                table.addTableColumn(added)
                return added
            }()
            if let current = table.tableColumns.firstIndex(of: tableColumn), current != index {
                table.moveColumn(current, toColumn: index)
            }
            if !(tableColumn.headerCell is ColumnHeaderCell) { tableColumn.headerCell = ColumnHeaderCell() }
            (tableColumn.headerCell as? ColumnHeaderCell)?.header = table.headerView
            tableColumn.title = column.id == "actions" ? "" : column.def.title
            tableColumn.headerCell.font = theme.font(.small)
            let least = CGFloat(column.def.minWidth) * scale
            tableColumn.minWidth = min(tableColumn.minWidth, least)
            if abs(tableColumn.width - column.points(scale)) >= 1 { tableColumn.width = column.points(scale) }
            tableColumn.minWidth = least
            tableColumn.isHidden = !shown.contains(column.id)
            let indicator = sort?.ascending == true ? "NSAscendingSortIndicator" : "NSDescendingSortIndicator"
            table.setIndicatorImage(sort?.column == column.id ? NSImage(named: indicator) : nil, in: tableColumn)
        }
    }

    @MainActor static func fitWidth(_ table: NSTableView, index: Int, theme: Theme) -> CGFloat {
        let step = theme.spacing(1)
        let column = table.tableColumns[index]
        var width = max(column.minWidth, column.headerCell.cellSize.width + 3 * step)
        var measured = false
        table.enumerateAvailableRowViews { row, _ in
            guard !row.isGroupRowStyle, let cell = row.view(atColumn: index) as? NSTableCellView, let label = cell.textField else { return }
            let text = (cell as? TransferPathCell)?.path ?? label.stringValue
            let size = (text as NSString).size(withAttributes: [.font: label.font ?? theme.font(.body)])
            width = max(width, size.width + label.frame.minX + 2 * step)
            measured = true
        }
        return measured ? (width / step).rounded(.up) * step : column.width
    }

    @MainActor static func edit(_ table: NSTableView, columns: [LayoutColumn], scale: CGFloat) -> ColumnsEdit? {
        let order = table.tableColumns.map(\.identifier.rawValue)
        var resized: [String: UInt32] = [:]
        for tableColumn in table.tableColumns {
            guard let column = columns.first(where: { $0.id == tableColumn.identifier.rawValue }),
                abs(tableColumn.width - column.points(scale)) >= 1
            else { continue }
            let step = 8 * scale
            let snapped = max((tableColumn.minWidth / step).rounded(.up), (tableColumn.width / step).rounded()) * step
            tableColumn.width = snapped
            if abs(snapped - column.points(scale)) >= 1 { resized[column.id] = UInt32((snapped / scale).rounded()) }
        }
        guard order != columns.map(\.id) || !resized.isEmpty else { return nil }
        return .arrange(order: order, resized: resized)
    }
}

@MainActor struct ColumnRecord {
    let table: String
    let defs: [ColumnDef]
    let settings: SettingsStore
    let status: PickStatus

    func columns() -> [LayoutColumn] {
        TableLayout.merge(defs, settings.table(table)?.columns ?? [])
    }

    func setVisible(_ id: String, _ visible: Bool) async {
        await apply(.visible(id: id, on: visible))
    }

    func moveColumn(_ id: String, by offset: Int) async {
        let columns = columns()
        let indexes = columns.indices.filter { !columns[$0].def.title.isEmpty && columns[$0].id != "actions" }
        var order = columns.map(\.id)
        guard let from = indexes.firstIndex(where: { order[$0] == id }) else { return }
        let to = min(max(from + offset, 0), indexes.count - 1)
        guard from != to else { return }
        var ids = indexes.map { order[$0] }
        ids.insert(ids.remove(at: from), at: to)
        for (index, value) in zip(indexes, ids) { order[index] = value }
        await apply(.arrange(order: order, resized: [:]))
    }

    func reset() async {
        await apply(.reset)
    }

    func apply(_ edit: ColumnsEdit) async {
        let pick = status.start()
        let result = await settings.editColumns(table: table, defs: defs, edit: edit)
        status.finish(pick, error: result.message)
    }
}

@MainActor protocol ColumnHeaderOwner: AnyObject {
    func headerChanged()
}

extension NSTableView {
    func reuse<View: NSView>(_ identifier: NSUserInterfaceItemIdentifier, make: () -> View) -> View {
        if let view = makeView(withIdentifier: identifier, owner: nil) as? View {
            view.stopRowMotion()
            return view
        }
        let view = make()
        view.identifier = identifier
        return view
    }

    func setHeaderTooltips(_ keys: [String: String]) {
        for column in tableColumns {
            if let key = keys[column.identifier.rawValue] { column.setHeaderTooltip(L(key)) }
        }
    }
}

extension NSTableColumn {
    func setHeaderTooltip(_ text: String) {
        headerCell.setAccessibilityHelp(text)
        guard let header = tableView?.headerView as? ColumnHeaderView, let theme = header.theme else { return }
        let target = header.subviews.first { $0.identifier == identifier && $0 is TooltipTarget } as? TooltipTarget ?? TooltipTarget()
        target.identifier = identifier
        target.configure(text, theme: theme)
        if target.superview == nil { header.addSubview(target) }
        header.needsLayout = true
    }
}

final class ColumnHeaderView: NSTableHeaderView {
    override func layout() {
        super.layout()
        guard let tableView else { return }
        for case let target as TooltipTarget in subviews {
            guard let id = target.identifier else { continue }
            let index = tableView.column(withIdentifier: id)
            target.frame = index < 0 || tableView.tableColumns[index].isHidden ? .zero : headerRect(ofColumn: index)
        }
    }

    var theme: Theme? {
        didSet { if theme != oldValue { needsDisplay = true } }
    }

    override func draw(_ dirtyRect: NSRect) {
        if let theme {
            theme.nsColor(.background).setFill()
            dirtyRect.fill()
            let line = CGFloat(theme.metrics.separator)
            theme.nsColor(.separator).setFill()
            NSRect(x: dirtyRect.minX, y: bounds.maxY - line, width: dirtyRect.width, height: line).fill()
        }
        super.draw(dirtyRect)
    }

    override func accessibilityPerformShowMenu() -> Bool {
        guard let root = window?.contentView else { return false }
        let point = convert(NSPoint(x: visibleRect.midX, y: visibleRect.midY), to: nil)
        guard let click = ContextClick.Click.find(at: point, in: root) else { return false }
        click.open(at: point)
        return true
    }

    private let guide = NSView()
    private let hint = NSTextField(labelWithString: "")

    override func mouseDown(with event: NSEvent) {
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(showWidth(_:)), name: NSTableView.columnDidResizeNotification, object: tableView)
        super.mouseDown(with: event)
        needsLayout = true
        center.removeObserver(self, name: NSTableView.columnDidResizeNotification, object: tableView)
        guide.removeFromSuperview()
        hint.removeFromSuperview()
        (tableView?.delegate as? ColumnHeaderOwner)?.headerChanged()
    }

    @objc private func showWidth(_ notification: Notification) {
        guard let theme, let tableView, let scroll = tableView.enclosingScrollView,
              tableView.tableColumns.indices.contains(resizedColumn) else { return }
        let column = tableView.tableColumns[resizedColumn]
        let rect = convert(headerRect(ofColumn: resizedColumn), to: scroll)
        let gap = theme.spacing(2)
        if guide.superview == nil {
            guide.wantsLayer = true
            guide.layer?.backgroundColor = theme.nsColor(.statusInfo).cgColor
            hint.font = theme.font(.small)
            hint.textColor = theme.nsColor(.textEmphasis)
            hint.alignment = .center
            hint.wantsLayer = true
            hint.layer?.backgroundColor = theme.nsColor(.control).cgColor
            hint.layer?.cornerRadius = CGFloat(theme.metrics.radius)
            scroll.addSubview(guide)
            scroll.addSubview(hint)
        }
        guide.frame = NSRect(x: rect.maxX, y: 0, width: CGFloat(theme.metrics.separator), height: scroll.bounds.height)
        let width = Int((column.width / CGFloat(theme.metrics.scale)).rounded())
        let title = column.identifier.rawValue == "actions" ? L("hosts-column-actions") : column.title
        hint.stringValue = "\(title) · \(width) px"
        let size = hint.intrinsicContentSize
        let w = size.width + gap * 2
        let x = rect.maxX + gap + w <= scroll.bounds.width ? rect.maxX + gap : rect.maxX - gap - w
        hint.frame = NSRect(x: max(0, x), y: rect.midY - size.height / 2, width: w, height: size.height)
    }
}

final class ColumnHeaderCell: NSTableHeaderCell {
    var leading: CGFloat = 0
    unowned(unsafe) var header: NSTableHeaderView?

    override func accessibilityPerformShowMenu() -> Bool {
        header?.accessibilityPerformShowMenu() ?? false
    }

    static func layout(width: CGFloat, title: CGFloat, chevron: CGFloat?, inset: CGFloat) -> (title: CGFloat, chevron: CGFloat) {
        let room = max(width - 2 * inset - (chevron.map { $0 + inset } ?? 0), 0)
        return (room, inset + min(title, room) + inset)
    }

    override func draw(withFrame cellFrame: NSRect, in controlView: NSView) {
        guard let header = controlView as? ColumnHeaderView, let theme = header.theme else {
            return super.draw(withFrame: cellFrame, in: controlView)
        }
        let line = CGFloat(theme.metrics.separator)
        let inset = theme.spacing(1)
        theme.nsColor(.background).setFill()
        cellFrame.fill()
        theme.nsColor(.separator).setFill()
        NSRect(x: cellFrame.minX, y: cellFrame.maxY - line, width: cellFrame.width, height: line).fill()
        let index = header.column(at: NSPoint(x: cellFrame.midX, y: cellFrame.midY))
        let indicator = header.tableView.flatMap { table in index >= 0 ? table.indicatorImage(in: table.tableColumns[index]) : nil }
        let color = theme.nsColor(indicator == nil ? .textTertiary : .text)
        let paragraph = NSMutableParagraphStyle()
        paragraph.lineBreakMode = .byTruncatingTail
        let attributes: [NSAttributedString.Key: Any] = [.font: theme.font(.small, weight: indicator == nil ? .regular : .semibold), .foregroundColor: color, .paragraphStyle: paragraph]
        let title = stringValue as NSString
        let size = title.size(withAttributes: attributes)
        let chevron = indicator.map { indicator in
            let ascending = indicator.name() == "NSAscendingSortIndicator"
            return NSImage.icon(ascending ? .caretUp : .caretDown, size: CGFloat(theme.metrics.caption) * 0.8, color: color)
        }
        let layout = Self.layout(width: cellFrame.width - leading, title: size.width, chevron: chevron?.size.width, inset: inset)
        let offset = alignment == .right ? max(0, layout.title - size.width) : 0
        title.draw(
            in: NSRect(x: cellFrame.minX + leading + inset + offset, y: cellFrame.midY - size.height / 2, width: layout.title - offset, height: size.height),
            withAttributes: attributes
        )
        guard let chevron else { return }
        let frame = NSRect(origin: NSPoint(x: cellFrame.minX + leading + offset + layout.chevron, y: cellFrame.midY - chevron.size.height / 2), size: chevron.size)
        chevron.draw(in: frame, from: .zero, operation: .sourceOver, fraction: 1, respectFlipped: true, hints: nil)
    }
}
