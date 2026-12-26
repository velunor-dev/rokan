// AppKit file table. Fetching a row can advance FilesStore, so only mark cells drawn for the committed snapshot.
// Resolve gestures against one current revision before queuing work. Keep scroll position for the same session
// and byte-identical path. Compare resizes against applied widths, including AppKit rounding and name expansion.
//
// Accept only file URLs and require the validated place, row and byte-exact folder ID at drop time. A row can
// move beneath the highlight. For outgoing promises retain the weak delegate in provider.userInfo and capture
// the place, row and lock generation at drag start. Cancel before downloading if the generation changed.
// The nonisolated(unsafe) completion capture relies on AppKit's default main-thread delivery and one main-thread
// call per promise. Revisit it before providing an operation queue.
// shortcut: each dragged row asks the menu on its own, one pass over the listing per row; give the table a shared lookup
// when dragging thousands of rows out of a very large directory matters.
import AppKit
import RokanCore
import RokanKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor protocol FileTableActions {
    func open(at place: FilesPlace, row: String) async
    func up(session: String) async
    func rename(at place: FilesPlace, revision: UInt64, row: String, name: String)
    func delete(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) async
    func download(at place: FilesPlace, rows: [String]) async
    func menu(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) -> NSMenu?
    func upload(at place: FilesPlace, local: [String], into row: String?) async
    func promise(at place: FilesPlace, row: String, to path: String) async -> (any Error)?
}

struct FileTable: NSViewRepresentable {
    let store: FilesStore
    let record: ColumnRecord
    let columns: [LayoutColumn]
    let theme: Theme
    let width: CGFloat
    let settings: SettingsStore
    let window: WindowState
    let model: AppModel
    let actions: any FileTableActions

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
        enum Event: Equatable {
            case refreshed(String)
        }

        typealias Picked = (place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)])

        struct DropTarget: Equatable {
            let place: FilesPlace
            let into: String?
            let row: Int

            static func == (a: Self, b: Self) -> Bool {
                a.place == b.place && a.place.dir.utf8.elementsEqual(b.place.dir.utf8) && a.row == b.row && a.into.map { Array($0.utf8) } == b.into.map { Array($0.utf8) }
            }
        }

        private struct Shape: Equatable {
            let columns: [ColumnDef]
            let theme: Theme
            let session: String?
            let path: String
            let visit: UInt64
            let rows: Int
        }

        static let actions = NSUserInterfaceItemIdentifier("actions")

        private(set) var parent: FileTable
        private let scroll = OverlayScrollView()
        private let table = FileTableView()
        private var shape: Shape?
        private var revision: UInt64?
        private var sort: SortState?
        private var drawn: [Int: FileRow] = [:]
        private var dropped: DropTarget?
        private var fitted: [LayoutColumn] = []
        private var committing = false
        private(set) var reloads = 0
        var drawnCount: Int {
            drawn.count
        }
        var probe: (@MainActor (Event) -> Void)?

        init(_ parent: FileTable) {
            self.parent = parent
        }

        private var store: FilesStore {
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
            table.allowsMultipleSelection = true
            table.dataSource = self
            table.delegate = self
            table.target = self
            table.doubleAction = #selector(doubleClick(_:))
            table.setAccessibilityIdentifier("files-table")
            table.registerForDraggedTypes([.fileURL])
            table.setDraggingSourceOperationMask(.copy, forLocal: false)
            table.setDraggingSourceOperationMask([], forLocal: true)
            scroll.documentView = table
            parent.window.files.table = table
            observe()
            return scroll
        }

        private func observe() {
            withObservationTracking {
                _ = store.session
                _ = store.snapshot
                _ = store.selectedRows
            } onChange: { [weak self] in
                RunLoop.main.perform(inModes: [.common]) {
                    MainActor.assumeIsolated {
                        self?.observe()
                        self?.commit()
                    }
                }
            }
        }

        func update(_ parent: FileTable) {
            self.parent = parent
            let scale = CGFloat(parent.theme.metrics.scale)
            fitted = TableLayout.fill(TableLayout.fit(parent.columns, available: parent.width, scale: scale), available: parent.width, scale: scale)
            layout()
            commit()
        }

        private func layout() {
            sort = store.snapshot.sort
            TableLayout.apply(fitted, to: table, width: parent.width, sort: store.snapshot.sort, theme: parent.theme)
        table.setHeaderTooltips([
            "mode": "ui-tip-col-mode", "owner": "ui-tip-col-owner"
        ])
            table.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("size"))?.headerCell.alignment = .right
        }

        private var currentShape: Shape {
            let snapshot = store.snapshot
            return Shape(
                columns: snapshot.columns, theme: parent.theme, session: store.session, path: snapshot.path, visit: snapshot.visit,
                rows: Int(snapshot.shown)
            )
        }

        var displaysCurrent: Bool {
            shape == currentShape && revision == store.snapshot.revision
        }

        private func commit() {
            let shape = currentShape
            let revision = store.snapshot.revision
            committing = true
            defer { committing = false }
            if store.snapshot.sort != sort { layout() }
            if shape != self.shape {
                reload(shape, revision: revision)
            } else if revision != self.revision {
                self.revision = revision
                refresh()
            }
            guard store.snapshot.revision == revision else { return }
            if table.selectedRowIndexes != store.selectedRows { table.selectRowIndexes(store.selectedRows, byExtendingSelection: false) }
            reveal()
        }

        private func reload(_ shape: Shape, revision: UInt64) {
            let keep = self.shape.map { $0.session == shape.session && $0.path.utf8.elementsEqual(shape.path.utf8) } ?? false
            let clip = scroll.contentView
            let origin = keep ? clip.bounds.origin : NSPoint(x: clip.bounds.minX, y: -clip.contentInsets.top)
            (self.shape, self.revision, drawn) = (shape, revision, [:])
            table.reloadData()
            reloads += 1
            clip.scroll(to: clip.constrainBoundsRect(NSRect(origin: origin, size: clip.bounds.size)).origin)
            scroll.reflectScrolledClipView(clip)
        }

        private func refresh() {
            let revision = store.snapshot.revision
            var views: [(NSTableRowView, Int)] = []
            table.enumerateAvailableRowViews { views.append(($0, $1)) }
            for (view, row) in views {
                let file = store.row(at: row)
                guard store.snapshot.revision == revision else { return }
                if let file, let old = drawn[row], file == old, file.id.utf8.elementsEqual(old.id.utf8) { continue }
                drawn[row] = file
                for (column, tableColumn) in table.tableColumns.enumerated() {
                    if let cell = view.view(atColumn: column) as? NSView { show(cell, column: tableColumn.identifier.rawValue, file: file) }
                }
                if let file { probe?(.refreshed(file.id)) }
            }
        }

        func numberOfRows(in tableView: NSTableView) -> Int {
            shape?.rows ?? 0
        }

        func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
            guard let id = tableColumn?.identifier.rawValue else { return nil }
            let file = store.row(at: row)
            drawn[row] = displaysCurrent ? file : nil
            let cell: NSView = switch id {
            case "name": reuse(FileNameCell.reuse) { FileNameCell() }
            case "actions":
                reuse(FileActionsCell.reuse) {
                    let cell = FileActionsCell()
                    cell.onAction = { [weak self] in self?.perform($0, id: $1, from: $2) }
                    return cell
                }
            default:
                reuse(TextCell.text) { TextCell(identifier: TextCell.text) }
            }
            show(cell, column: id, file: file)
            if let cell = cell as? FileActionsCell { reveal(cell, row: row) }
            if let cell = cell as? FileNameCell { spin(cell, row: row) }
            return cell
        }

        private func spin(_ cell: FileNameCell, row: Int) {
            let opening = store.snapshot.opening?.row
            let busy = opening.map { drawn[row]?.id.utf8.elementsEqual($0.utf8) == true } ?? false
            guard busy != (cell.spinner != nil) else { return }
            let spinner = Spinner().modifier(MotionSetting()).environment(parent.settings).environment(parent.window)
            cell.spinner = busy ? NSHostingView(rootView: spinner) : nil
        }

        private func reveal(_ cell: FileActionsCell, row: Int) {
            cell.enabled = store.snapshot.actionable
            cell.revealed = row == table.hovered || table.isRowSelected(row)
        }

        func reveal() {
            let column = table.column(withIdentifier: Self.actions)
            let name = table.column(withIdentifier: NSUserInterfaceItemIdentifier("name"))
            table.enumerateAvailableRowViews { view, row in
                (view as? HostRowView)?.highlighted = row == table.hovered
                if name >= 0, let cell = view.view(atColumn: name) as? FileNameCell { spin(cell, row: row) }
                if column >= 0, let cell = view.view(atColumn: column) as? FileActionsCell { reveal(cell, row: row) }
            }
        }

        func point() {
            store.point(row: displaysCurrent ? table.hovered : -1)
        }

        func perform(_ action: FileRowAction, id: String, from view: NSView) {
            let row = table.row(for: view)
            guard row >= 0, let picked = resolve([row]), let file = picked.rows.first, file.id.utf8.elementsEqual(id.utf8),
                store.snapshot.actionable
            else { return }
            let (actions, place) = (parent.actions, picked.place)
            if action == .more {
                if let menu = actions.menu(at: place, revision: picked.revision, rows: picked.rows) { view.showActions(menu) }
                return
            }
            guard allows(action == .download ? .download : .open, picked) else { return }
            Task {
                if action == .download { await actions.download(at: place, rows: [id]) } else { await actions.open(at: place, row: id) }
            }
        }

        private func show(_ cell: NSView, column: String, file: FileRow?) {
            let theme = parent.theme
            switch cell {
            case let cell as FileNameCell:
                cell.show(file, theme: theme)
            case let cell as FileActionsCell:
                cell.show(file, theme: theme)
            case let cell as TextCell:
                let (text, font, color): (String, NSFont, ThemeColorName) = switch column {
                case "size": (file?.sizeText ?? "", theme.font(.numeric), .textSecondary)
                case "modified": (file?.modifiedText ?? "", theme.font(.body), .textSecondary)
                case "mode": (file?.modeText ?? "", theme.font(.mono), .textSecondary)
                case "owner": (file?.owner ?? "", theme.font(.body), .textSecondary)
                default: ("", theme.font(.body), .text)
                }
                cell.label.alignment = column == "size" ? .right : .natural
                cell.show(text, font: font, color: theme.nsColor(file?.usable == false ? .textTertiary : color), theme: theme)
            default: break
            }
        }

        func tableView(_ tableView: NSTableView, didRemove rowView: NSTableRowView, forRow row: Int) {
            drawn[row] = nil
        }

        func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
            let view = reuse(HostRowView.reuse) { HostRowView() }
            view.theme = parent.theme
            view.highlighted = row == table.hovered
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
            let (store, status) = (store, parent.window.filesStatus)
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

        func tableViewSelectionDidChange(_ notification: Notification) {
            reveal()
            guard !committing, displaysCurrent else { return }
            store.select(rows: table.selectedRowIndexes)
        }

        func resolve(_ rows: IndexSet) -> Picked? {
            guard displaysCurrent, let place = store.place else { return nil }
            let revision = store.snapshot.revision
            var resolved: [(id: String, name: String)] = []
            for row in rows {
                guard let file = store.row(at: row), store.snapshot.revision == revision else { return nil }
                resolved.append((file.id, file.name))
            }
            return (place, revision, resolved)
        }

        private func allows(_ action: FileAction, _ picked: Picked) -> Bool {
            store.menu(at: picked.place, rows: picked.rows.map { $0.id }).contains { $0.action == action && $0.enabled }
        }

        @objc func doubleClick(_ sender: Any?) {
            open(row: table.clickedRow)
        }

        func open(row: Int) {
            guard row >= 0, let picked = resolve([row]), let file = picked.rows.first, allows(.open, picked) else { return }
            let (actions, place) = (parent.actions, picked.place)
            Task { await actions.open(at: place, row: file.id) }
        }

        func openSelected() {
            guard table.selectedRowIndexes.count == 1 else { return }
            open(row: table.selectedRow)
        }

        func up() {
            guard displaysCurrent, let session = store.session, FilesPanelModel.canUp(store.snapshot) else { return }
            let actions = parent.actions
            Task { await actions.up(session: session) }
        }

        func renameSelected() {
            guard table.selectedRowIndexes.count == 1, let picked = resolve(table.selectedRowIndexes), let file = picked.rows.first,
                allows(.rename, picked)
            else { return }
            parent.actions.rename(at: picked.place, revision: picked.revision, row: file.id, name: file.name)
        }

        func deleteSelected() {
            guard !table.selectedRowIndexes.isEmpty, let picked = resolve(table.selectedRowIndexes), allows(.delete, picked) else { return }
            let actions = parent.actions
            Task { await actions.delete(at: picked.place, revision: picked.revision, rows: picked.rows) }
        }

        func menu(clicked row: Int) -> NSMenu? {
            let selected = table.selectedRowIndexes
            let rows = row < 0 ? IndexSet() : selected.contains(row) ? selected : IndexSet(integer: row)
            guard let picked = resolve(rows) else { return nil }
            return parent.actions.menu(at: picked.place, revision: picked.revision, rows: picked.rows)
        }

        private static func paths(_ info: any NSDraggingInfo) -> [String] {
            let urls = info.draggingPasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
            return urls?.map(\.path) ?? []
        }

        func dropTarget(_ info: any NSDraggingInfo, row: Int, operation: NSTableView.DropOperation) -> DropTarget? {
            guard info.draggingSource == nil, !Self.paths(info).isEmpty, let picked = resolve([]) else { return nil }
            let revision = store.snapshot.revision
            let file = operation == .on ? store.row(at: row) : nil
            guard store.snapshot.revision == revision else { return nil }
            let folder = file.flatMap { $0.kind == .folder && $0.usable ? $0.id : nil }
            guard store.files.canDrop(place: picked.place, into: folder) else { return nil }
            return DropTarget(place: picked.place, into: folder, row: folder == nil ? -1 : row)
        }

        func tableView(
            _ tableView: NSTableView, validateDrop info: any NSDraggingInfo, proposedRow row: Int,
            proposedDropOperation dropOperation: NSTableView.DropOperation
        ) -> NSDragOperation {
            dropped = dropTarget(info, row: row, operation: dropOperation)
            guard let dropped else { return [] }
            tableView.setDropRow(dropped.row, dropOperation: .on)
            return .copy
        }

        func tableView(_ tableView: NSTableView, acceptDrop info: any NSDraggingInfo, row: Int, dropOperation: NSTableView.DropOperation) -> Bool {
            guard let target = dropTarget(info, row: row, operation: dropOperation), target == dropped else { return false }
            let (actions, paths) = (parent.actions, Self.paths(info))
            Task { await actions.upload(at: target.place, local: paths, into: target.into) }
            return true
        }

        func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
            guard let picked = resolve([row]), let file = store.row(at: row), allows(.download, picked) else { return nil }
            let named = UTType(filenameExtension: (file.name as NSString).pathExtension).flatMap { $0.conforms(to: .data) ? $0 : nil }
            let type = file.kind == .folder ? .folder : named ?? .data
            let promise = FilePromise(actions: parent.actions, place: picked.place, row: file.id, name: file.name, model: parent.model)
            let provider = NSFilePromiseProvider(fileType: type.identifier, delegate: promise)
            provider.userInfo = promise
            return provider
        }
    }
}

@MainActor final class FilePromise: NSObject, NSFilePromiseProviderDelegate {
    private let actions: any FileTableActions
    private let place: FilesPlace
    private let row: String
    private let name: String
    private let model: AppModel
    private let lock: UInt64

    init(actions: any FileTableActions, place: FilesPlace, row: String, name: String, model: AppModel) {
        (self.actions, self.place, self.row, self.name, self.model) = (actions, place, row, name, model)
        lock = model.lockGeneration
    }

    func filePromiseProvider(_ filePromiseProvider: NSFilePromiseProvider, fileNameForType fileType: String) -> String {
        name
    }

    nonisolated func filePromiseProvider(
        _ filePromiseProvider: NSFilePromiseProvider, writePromiseTo url: URL, completionHandler: @escaping ((any Error)?) -> Void
    ) {
        nonisolated(unsafe) let completionHandler = completionHandler
        Task { @MainActor in
            guard model.lockGeneration == lock else { return completionHandler(CocoaError(.userCancelled)) }
            completionHandler(await actions.promise(at: place, row: row, to: url.path))
        }
    }
}

final class FileTableView: MenuTableView {
    private(set) var hovered = -1
    private var tracking: NSTrackingArea?

    private var coordinator: FileTable.Coordinator? {
        delegate as? FileTable.Coordinator
    }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        guard tracking == nil else { return }
        let area = NSTrackingArea(rect: .zero, options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow, .inVisibleRect], owner: self)
        addTrackingArea(area)
        tracking = area
    }

    override func mouseMoved(with event: NSEvent) {
        super.mouseMoved(with: event)
        hover(row(at: convert(event.locationInWindow, from: nil)))
    }

    override func mouseExited(with event: NSEvent) {
        super.mouseExited(with: event)
        hover(-1)
    }

    override func scrollWheel(with event: NSEvent) {
        super.scrollWheel(with: event)
        guard let window else { return }
        let point = convert(window.mouseLocationOutsideOfEventStream, from: nil)
        hover(visibleRect.contains(point) ? row(at: point) : -1)
    }

    func hover(_ row: Int) {
        guard row != hovered else { return }
        hovered = row
        coordinator?.reveal()
        coordinator?.point()
    }

    override func keyDown(with event: NSEvent) {
        switch (event.specialKey, event.modifierFlags.contains(.command)) {
        case (.carriageReturn?, false), (.enter?, false): coordinator?.renameSelected()
        case (.delete?, true): coordinator?.deleteSelected()
        case (.downArrow?, true): coordinator?.openSelected()
        case (.upArrow?, true): coordinator?.up()
        default: super.keyDown(with: event)
        }
    }

    override func contextItems(for event: NSEvent) -> NSMenu? {
        _ = super.contextItems(for: event)
        return coordinator?.menu(clicked: row(at: convert(event.locationInWindow, from: nil)))
    }
}
