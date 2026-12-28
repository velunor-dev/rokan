// File table tests cover rendering, stale gestures and drag promises with a recording action target.
// An unnotified Bridge lets tests advance the store synchronously before the table commits on the next turn.
// Allow queued actions to run before checking for no calls. Package tests build menus without tracking them.
// Use DragInfo and invoke promises directly. NSTableView does not expose the proposed drop row, so pass the
// validated target to acceptDrop. See FilesHostTests for the double-click limitation.
import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing
import UniformTypeIdentifiers

@MainActor private final class RecordingActions: FileTableActions {
    struct Row: Equatable {
        let id: String
        let name: String
    }

    enum Call: Equatable {
        case open(FilesPlace, String)
        case up(String)
        case rename(FilesPlace, String, String)
        case delete(FilesPlace, [Row])
        case download(FilesPlace, [String])
        case menu(FilesPlace, [Row])
        case upload(FilesPlace, [String], String?)
        case promise(FilesPlace, String, String)
    }

    final class Pin: NSObject {
        let place: FilesPlace
        let revision: UInt64
        let rows: [Row]

        init(place: FilesPlace, revision: UInt64, rows: [Row]) {
            self.place = place
            self.revision = revision
            self.rows = rows
        }

        @objc func choose(_ sender: Any?) {}
    }

    var calls: [Call] = []
    var promised: (any Error)?
    var holding = false
    var held: CheckedContinuation<Void, Never>?
    private(set) var menus: [NSMenu] = []

    func open(at place: FilesPlace, row: String) async { calls.append(.open(place, row)) }

    func up(session: String) async { calls.append(.up(session)) }

    func rename(at place: FilesPlace, revision: UInt64, row: String, name: String) { calls.append(.rename(place, row, name)) }

    func delete(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) async {
        calls.append(.delete(place, rows.map { Row(id: $0.id, name: $0.name) }))
    }

    func download(at place: FilesPlace, rows: [String]) async { calls.append(.download(place, rows)) }

    func menu(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) -> NSMenu? {
        let rows = rows.map { Row(id: $0.id, name: $0.name) }
        calls.append(.menu(place, rows))
        let pin = Pin(place: place, revision: revision, rows: rows)
        let item = NSMenuItem(title: "recorded", action: #selector(Pin.choose(_:)), keyEquivalent: "")
        item.target = pin
        item.representedObject = pin
        let menu = NSMenu()
        menu.addItem(item)
        menus.append(menu)
        return menu
    }

    func upload(at place: FilesPlace, local: [String], into row: String?) async {
        calls.append(.upload(place, local, row))
    }

    func promise(at place: FilesPlace, row: String, to path: String) async -> (any Error)? {
        calls.append(.promise(place, row, path))
        if holding { await withCheckedContinuation { held = $0 } }
        return promised
    }
}

extension NSView {
    var testDescendants: [NSView] { subviews.flatMap { [$0] + $0.testDescendants } }
}

@MainActor func animates(_ key: String, _ view: NSView?) -> Bool {
    ([view] + (view?.testDescendants ?? [])).contains { $0?.layer?.animation(forKey: key) != nil }
}

extension NSHostingView {
    func testWindow(width: CGFloat, height: CGFloat) -> NSWindow {
        sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = self
        return frame
    }
}

private struct TableHost: View {
    let store: FilesStore
    let settings: SettingsStore
    let model: AppModel
    let window: WindowState
    let actions: RecordingActions
    let width: CGFloat

    var body: some View {
        let record = ColumnRecord(table: "files", defs: store.snapshot.columns, settings: settings, status: window.filesStatus)
        FileTable(
            store: store, record: record, columns: record.columns(), theme: settings.theme, width: width, settings: settings,
            window: window, model: model, actions: actions
        )
    }
}

@MainActor private final class Delivery {
    var results: [(any Error)?] = []
    var onMain: [Bool] = []
}

@MainActor private struct Scene: HostedScene {
    let fixture: Fixture
    let stores: Stores
    let store: FilesStore
    let host: String
    let session: String
    let window: WindowState
    let actions: RecordingActions
    let hosting: NSView
    let frame: NSWindow

    static func make(silent: Bool = false, windows: Bool = false) async throws -> (Scene, FileTableView, FileTable.Coordinator) {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let host = windows ? try #require(await fixture.app.mockDesktops(scene: .mixed)?.first) : Fixture.Showcase.hosts[0]
        let session = try await fixture.opened(stores, host: host).session
        let store = silent ? FilesStore(files: fixture.app.files(), bridge: Bridge()) : stores.files
        let window = WindowState()
        let actions = RecordingActions()
        let width: CGFloat = 900
        let hosting = NSHostingView(
            rootView: TableHost(store: store, settings: fixture.model.settings, model: fixture.model, window: window, actions: actions, width: width)
        )
        let frame = hosting.testWindow(width: width, height: 600)
        let scene = Scene(
            fixture: fixture, stores: stores, store: store, host: host, session: session, window: window, actions: actions,
            hosting: hosting, frame: frame
        )
        do {
            try await scene.until { scene.committed }
            return (scene, try #require(scene.table), try #require(scene.coordinator))
        } catch {
            scene.close()
            throw error
        }
    }

    var table: FileTableView? {
        hosting.testDescendants.lazy.compactMap { $0 as? FileTableView }.first
    }

    var coordinator: FileTable.Coordinator? { table?.delegate as? FileTable.Coordinator }

    var place: FilesPlace? { store.place }

    var committed: Bool { table?.numberOfRows == Int(store.snapshot.shown) && coordinator?.displaysCurrent == true }

    func cell<Cell: NSView>(_ column: String, _ row: Int, as type: Cell.Type) -> Cell? {
        guard let table else { return nil }
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0 else { return nil }
        return table.view(atColumn: index, row: row, makeIfNecessary: true) as? Cell
    }

    func names() -> [String] {
        guard let table else { return [] }
        return (0..<table.numberOfRows).map { cell("name", $0, as: FileNameCell.self)?.label.stringValue ?? "" }
    }

    func index(_ name: String) throws -> Int {
        try #require((0..<Int(store.snapshot.shown)).first { store.row(at: $0)?.name == name })
    }

    func file(_ name: String) throws -> FileRow { try #require(store.row(at: try index(name))) }

    func pair(_ name: String) throws -> RecordingActions.Row {
        let file = try file(name)
        return RecordingActions.Row(id: file.id, name: file.name)
    }

    func cells(_ row: Int) -> [String] {
        [
            cell("name", row, as: FileNameCell.self)?.label.stringValue ?? "", cell("size", row, as: TextCell.self)?.label.stringValue ?? "",
            cell("modified", row, as: TextCell.self)?.label.stringValue ?? "", cell("mode", row, as: TextCell.self)?.label.stringValue ?? "",
        ]
    }

    func texts(_ file: FileRow?) -> [String] {
        [file?.name ?? "", file?.sizeText ?? "", file?.modifiedText ?? "", file?.modeText ?? ""]
    }

    func key(_ characters: String, code: UInt16, command: Bool = false, arrow: Bool = false) {
        var flags: NSEvent.ModifierFlags = command ? [.command] : []
        if arrow { flags.formUnion([.numericPad, .function]) }
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: frame.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
        )!
        table?.keyDown(with: event)
    }

    func returnKey() { key("\r", code: 36) }
    func commandDelete() { key(String(UnicodeScalar(NSDeleteCharacter)!), code: 51, command: true) }
    func commandDown() { key(String(UnicodeScalar(NSDownArrowFunctionKey)!), code: 125, command: true, arrow: true) }
    func commandUp() { key(String(UnicodeScalar(NSUpArrowFunctionKey)!), code: 126, command: true, arrow: true) }

    func rightClick(at point: NSPoint) throws -> NSMenu? {
        let table = try #require(table)
        let event = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: table.convert(point, to: nil), modifierFlags: [], timestamp: 0,
                windowNumber: frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )
        )
        return table.contextItems(for: event)
    }

    func rightClick(row: Int) throws -> NSMenu? {
        let rect = try #require(table).rect(ofRow: row)
        return try rightClick(at: NSPoint(x: rect.midX, y: rect.midY))
    }

    func rightClickBelowRows() throws -> NSMenu? {
        let table = try #require(table)
        let y = table.rect(ofRow: table.numberOfRows - 1).maxY + table.rowHeight
        try #require(y < table.bounds.maxY)
        return try rightClick(at: NSPoint(x: table.bounds.midX, y: y))
    }

    func select(_ rows: IndexSet) { table?.selectRowIndexes(rows, byExtendingSelection: false) }

    func validate(_ info: DragInfo, row: Int, _ operation: NSTableView.DropOperation) throws -> FileTable.Coordinator.DropTarget? {
        let (table, coordinator) = (try #require(table), try #require(coordinator))
        let target = coordinator.dropTarget(info, row: row, operation: operation)
        #expect(coordinator.tableView(table, validateDrop: info, proposedRow: row, proposedDropOperation: operation) == (target == nil ? [] : .copy))
        return target
    }

    func accept(_ info: DragInfo, row: Int) throws -> Bool {
        try #require(coordinator).tableView(try #require(table), acceptDrop: info, row: row, dropOperation: .on)
    }

    func calls(_ expected: [RecordingActions.Call]) async throws {
        try await until { actions.calls.count >= expected.count }
        #expect(actions.calls == expected)
        actions.calls = []
    }

    func disconnect() async throws {
        #expect(fixture.app.mockDisconnect(session: session))
        try await until { store.snapshot.status == .offline && committed }
    }

    func reconnect() async throws {
        #expect(fixture.app.mockReconnected(session: session))
        try await until { store.snapshot.status == .ready && store.snapshot.actionable && committed }
    }

    func close() { fixture.close(frame) }
}

@MainActor @Suite(.serialized) struct FileTableTests {
    @Test func rowsShowRustsTexts() async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        #expect(table.accessibilityIdentifier() == "files-table")
        #expect(s.names() == ["logs", "releases", "app.sock", "backup.tar.gz", "current", "deploy.sh", "notes.txt"])
        let kinds: [String: String] = [
            "logs": L("ui-files-kind-folder"), "app.sock": L("ui-files-kind-other"), "current": L("ui-files-kind-link"),
            "deploy.sh": L("ui-files-kind-file"),
        ]
        for index in 0..<table.numberOfRows {
            let file = try #require(s.store.row(at: index))
            let name = try #require(s.cell("name", index, as: FileNameCell.self))
            #expect(name.label.accessibilityIdentifier() == "file-\(file.id)")
            if let kind = kinds[file.name] { #expect(name.icon.accessibilityLabel() == kind) }
            if file.kind == .folder { #expect(s.cell("size", index, as: TextCell.self)?.label.stringValue == "—") }
        }
        let deploy = try s.index("deploy.sh")
        let file = try s.file("deploy.sh")
        for (column, expected) in [("size", file.sizeText), ("owner", file.owner), ("modified", file.modifiedText), ("mode", "-rwxr-xr-x")] {
            let cell = try #require(s.cell(column, deploy, as: TextCell.self))
            #expect(!expected.isEmpty && cell.label.stringValue == expected, "deploy.sh \(column)")
        }

        #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/bad", entry: .unusable))
        #expect(await s.store.refresh(session: s.session).message == nil)
        try await s.until { s.committed && table.numberOfRows == 8 }
        let bad = try #require((0..<table.numberOfRows).first { s.store.row(at: $0)?.usable == false })
        #expect(s.cell("name", bad, as: FileNameCell.self)?.label.stringValue == "bad")
    }

    @Test func aLargeFolderFetchesOnlyVisibleBlocks() async throws {
        let (s, table, coordinator) = try await Scene.make()
        defer { s.close() }
        for n in 0..<5000 {
            let entry = MockEntry.file(size: UInt64(n + 1), modified: 1_700_000_000, mode: 0o644)
            #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/releases/41/f\(n)", entry: entry))
        }
        #expect(await s.store.go(session: s.session, path: "/home/mock/releases/41").message == nil)
        try await s.until { s.committed && table.numberOfRows == 5000 && table.rows(in: table.visibleRect).length > 0 }
        table.layoutSubtreeIfNeeded()
        #expect(s.cell("name", 0, as: FileNameCell.self)?.label.stringValue == "f0")
        table.scrollRowToVisible(4999)
        try await s.until {
            table.rows(in: table.visibleRect).contains(4999)
                && (table.view(atColumn: 0, row: 4999, makeIfNecessary: false) as? FileNameCell)?.label.stringValue == "f4999"
        }
        #expect(coordinator.drawnCount < 200)
    }

    @Test func aCellDrawnBeforeTheCommitIsRedrawnByIt() async throws {
        let (s, table, _) = try await Scene.make(silent: true)
        defer { s.close() }
        let place = try #require(s.place)
        let row = try s.index("backup.tar.gz")
        let notes = try s.file("notes.txt")
        try await s.fixture.app.files().rename(session: s.session, dir: place.dir, visit: place.visit, revision: s.store.snapshot.revision, row: notes.id, name: "b.txt")
        s.store.refresh()
        let now = try #require(s.store.row(at: row))
        #expect(now.name == "b.txt")
        #expect(table.numberOfRows == Int(s.store.snapshot.shown))
        let size = table.column(withIdentifier: NSUserInterfaceItemIdentifier("size"))
        table.reloadData(forRowIndexes: [row], columnIndexes: [size])
        #expect((table.view(atColumn: size, row: row, makeIfNecessary: false) as? TextCell)?.label.stringValue == now.sizeText)
        #expect((table.view(atColumn: 0, row: row, makeIfNecessary: false) as? FileNameCell)?.label.stringValue == "backup.tar.gz")

        try await s.until { s.committed }
        let file = try #require(s.store.row(at: row))
        #expect(s.cells(row) == s.texts(file))
        s.select([row])
        s.returnKey()
        #expect(s.actions.calls == [.rename(place, file.id, s.cells(row)[0])])
    }

    @Test func contextMenuRespectsClicksAndRetainsSelectionOnRelist() async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.place)
        let picked = [try s.pair("app.sock"), try s.pair("deploy.sh")]
        let indices = [try s.index("app.sock"), try s.index("deploy.sh")]
        s.select(IndexSet(indices))
        #expect(try s.rightClick(row: indices[0]) === s.actions.menus.last)
        #expect(try s.rightClick(row: try s.index("logs")) === s.actions.menus.last)
        #expect(try s.rightClickBelowRows() === s.actions.menus.last)
        try await s.calls([.menu(place, picked), .menu(place, [try s.pair("logs")]), .menu(place, [])])
        #expect(table.selectedRowIndexes == IndexSet(indices), "Context clicks preserve the selection")
        #expect(s.store.selection == picked.map(\.id))
        let menu = try #require(try s.rightClick(row: try s.index("deploy.sh")))
        let pin = try #require(menu.items.first?.target as? RecordingActions.Pin)
        let revision = s.store.snapshot.revision
        let backup = try s.file("backup.tar.gz")
        #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/\(backup.name)", entry: .file(size: 1, modified: 1, mode: 0o600)))
        #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/b.txt", entry: .file(size: 1, modified: 1, mode: 0o600)))
        #expect(await s.store.refresh(session: s.session).message == nil)
        try await s.until { s.store.snapshot.revision != revision && s.committed && table.selectedRowIndexes == [2, 6] }
        #expect(s.names() == ["logs", "releases", "app.sock", "b.txt", "backup.tar.gz", "current", "deploy.sh", "notes.txt"])
        #expect(try s.file("backup.tar.gz").sizeText != backup.sizeText)
        #expect(s.store.selection == picked.map(\.id))
        #expect(menu.items.first?.target as? RecordingActions.Pin === pin)
        #expect(pin.place == place && pin.revision == revision && pin.rows == picked, "A relist must not retarget an open menu")
    }

    @Test(arguments: [false, true]) func selectionAndScrollFollowFiles(reconnect: Bool) async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        for dir in ["41", "42"] {
            for n in 0..<60 {
                let entry = MockEntry.file(size: 1, modified: 1_700_000_000, mode: 0o644)
                #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/releases/\(dir)/f\(n)", entry: entry))
            }
        }
        #expect(await s.store.go(session: s.session, path: "/home/mock/releases/41").message == nil)
        try await s.until { s.committed && table.numberOfRows == 60 }
        let scroll = try #require(table.enclosingScrollView)
        let clip = scroll.contentView
        let top = NSPoint(x: clip.bounds.minX, y: -clip.contentInsets.top)
        clip.scroll(to: NSPoint(x: 0, y: (table.frame.height - clip.bounds.height) / 2))
        scroll.reflectScrolledClipView(clip)
        let origin = clip.bounds.origin
        #expect(origin.y > top.y)
        s.select([20, 21])
        let ids = s.store.selection
        #expect(ids.count == 2)
        if reconnect {
            let visit = s.store.snapshot.visit
            try await s.disconnect()
            try await s.reconnect()
            #expect(s.store.snapshot.visit != visit, "Reconnect must refresh the listing")
            #expect(table.selectedRowIndexes == [20, 21])
        } else {
            #expect(s.fixture.app.mockPut(connection: s.host, path: "/home/mock/releases/41/a.txt", entry: .file(size: 1, modified: 1, mode: 0o644)))
            #expect(await s.store.refresh(session: s.session).message == nil)
            try await s.until { s.committed && table.numberOfRows == 61 }
            #expect(table.selectedRowIndexes == [21, 22])
        }
        #expect(s.store.selection == ids)
        #expect(clip.bounds.origin == origin)

        #expect(await s.store.go(session: s.session, path: "/home/mock/releases/42").message == nil)
        try await s.until { s.committed && s.store.snapshot.path == "/home/mock/releases/42" }
        #expect(s.store.selection.isEmpty && table.selectedRowIndexes.isEmpty)
        #expect(clip.bounds.origin == top)
    }

    @Test func staleTableRejectsGesturesAndPendingDropsUntilCommit() async throws {
        let (s, table, _) = try await Scene.make(silent: true)
        defer { s.close() }
        s.select([0])
        #expect(s.store.selection == [try s.file("logs").id])
        #expect(try drag(s, row: try s.index("app.sock")) == nil)
        #expect(try drag(s, row: try s.index("notes.txt")) != nil)
        let info = files()
        defer { info.draggingPasteboard.releaseGlobally() }
        let row = try s.index("logs")
        #expect(try s.validate(info, row: row, .on)?.into == (try s.file("logs").id))
        try await s.fixture.app.files().go(session: s.session, path: "/home/mock/releases")
        s.store.refresh()
        #expect(s.store.snapshot.path == "/home/mock/releases" && table.numberOfRows == 7)
        #expect(table.selectedRowIndexes == [0])
        try #require(s.coordinator).open(row: 0)
        s.returnKey()
        s.commandDelete()
        s.commandDown()
        #expect(try s.rightClick(row: 0) == nil)
        #expect(try drag(s, row: 0) == nil)
        #expect(try !s.accept(info, row: row))
        #expect(try s.validate(info, row: row, .on) == nil)
        #expect(try !s.accept(info, row: -1), "Reject the pending drop before the listing commits")
        #expect(s.actions.calls.isEmpty)

        try await s.until { s.committed && table.numberOfRows == 2 }
        try await dropsIntoTheDirectory(s, info)
        #expect(try drag(s, row: 0) != nil)
        let place = try #require(s.place)
        #expect(place.dir == "/home/mock/releases")
        let first = try #require(s.store.row(at: 0))
        let pair = RecordingActions.Row(id: first.id, name: first.name)
        s.select([0])
        #expect(s.store.selection == [first.id])
        try #require(s.coordinator).open(row: 0)
        s.returnKey()
        s.commandDelete()
        #expect(try s.rightClick(row: 0) === s.actions.menus.last)
        let expected: [RecordingActions.Call] = [
            .rename(place, first.id, first.name), .menu(place, [pair]), .open(place, first.id), .delete(place, [pair]),
        ]
        try await s.until { s.actions.calls.count >= expected.count }
        #expect(expected.allSatisfy(s.actions.calls.contains))
    }

    @Test func headerClicksSortThroughRust() async throws {
        let (s, table, coordinator) = try await Scene.make()
        defer { s.close() }
        let size = try #require(table.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("size")))
        let mode = try #require(table.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("mode")))
        for ascending in [true, false] {
            coordinator.tableView(table, didClick: size)
            let indicator = ascending ? "NSAscendingSortIndicator" : "NSDescendingSortIndicator"
            try await s.until {
                s.store.snapshot.sort == SortState(column: "size", ascending: ascending)
                    && table.indicatorImage(in: size)?.name() == indicator
            }
        }
        let status = s.window.filesStatus
        let seeded = status.start()
        status.finish(seeded, error: "seeded")
        coordinator.tableView(table, didClick: mode)
        await Task { @MainActor in }.value
        try await s.until { s.committed }
        #expect(status.error == "seeded")
        #expect(s.store.snapshot.sort == SortState(column: "size", ascending: false))
        #expect(table.indicatorImage(in: mode) == nil)
    }

    @Test func keysAndDoubleClickAskForActions() async throws {
        let (s, table, coordinator) = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.place)
        #expect(table.doubleAction == #selector(FileTable.Coordinator.doubleClick(_:)))
        for name in ["logs", "notes.txt"] {
            coordinator.open(row: try s.index(name))
            try await s.calls([.open(place, try s.file(name).id)])
        }
        s.select([try s.index("releases")])
        s.commandDown()
        try await s.calls([.open(place, try s.file("releases").id)])
        s.commandUp()
        try await s.calls([.up(s.session)])
        s.returnKey()
        let releases = try s.file("releases")
        try await s.calls([.rename(place, releases.id, releases.name)])
        s.select([try s.index("deploy.sh"), try s.index("notes.txt")])
        s.returnKey()
        s.commandDown()
        s.commandDelete()
        try await s.calls([.delete(place, [try s.pair("deploy.sh"), try s.pair("notes.txt")])])

        try await s.disconnect()
        s.select([try s.index("logs")])
        coordinator.open(row: try s.index("logs"))
        s.commandDown()
        s.commandUp()
        s.returnKey()
        s.commandDelete()
        #expect(s.actions.calls.isEmpty)
        try await s.reconnect()
        s.commandUp()
        try await s.calls([.up(s.session)])
    }

    @Test func rowButtonsShowOnHoverAndAskForActions() async throws {
        let (s, table, coordinator) = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.place)
        let (deploy, logs, sock) = (try s.index("deploy.sh"), try s.index("logs"), try s.index("app.sock"))
        let cell = { (row: Int) in s.cell("actions", row, as: FileActionsCell.self) }
        let ids = { (row: Int) in cell(row)?.buttons.compactMap { $0.accessibilityIdentifier() } ?? [] }
        let id = try s.file("deploy.sh").id
        #expect(ids(deploy) == ["files-row-edit-\(id)", "files-row-download-\(id)"])
        let folder = try s.file("logs").id
        #expect(ids(logs) == ["files-row-open-\(folder)", "files-row-more-\(folder)"])
        #expect(ids(sock).isEmpty)
        #expect(cell(deploy)?.revealed == false)
        table.hover(deploy)
        #expect(cell(deploy)?.revealed == true && cell(logs)?.revealed == false)
        s.select([logs])
        table.hover(-1)
        #expect(cell(deploy)?.revealed == false && cell(logs)?.revealed == true)

        cell(logs)?.buttons.first?.performClick(nil)
        try await s.calls([.open(place, folder)])
        let buttons = try #require(cell(deploy)?.buttons)
        buttons[0].performClick(nil)
        try await s.calls([.open(place, id)])
        buttons[1].performClick(nil)
        try await s.calls([.download(place, [id])])
        coordinator.perform(.download, id: "other", from: buttons[1])
        coordinator.perform(.download, id: id, from: try #require(cell(logs)?.buttons.first))
        buttons[1].performClick(nil)
        try await s.calls([.download(place, [id])])
    }

    @Test func onlyTheRowBeingOpenedTurnsUntilItsListingIsBack() async throws {
        let (s, _, _) = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.place)
        let turning = {
            (0..<Int(s.store.snapshot.shown)).filter {
                guard let cell = s.cell("name", $0, as: FileNameCell.self) else { return false }
                #expect(cell.icon.isHidden == (cell.spinner != nil))
                return cell.spinner != nil
            }
        }
        #expect(turning().isEmpty)
        var opens: [Task<Void, Never>] = []
        for name in ["logs", "releases"] {
            let (index, id) = (try s.index(name), try s.file(name).id)
            #expect(s.fixture.app.mockHold(call: MockCall.filesList))
            opens.append(Task { await s.store.enter(at: place, row: id) })
            try await s.until { turning() == [index] }
            #expect(s.store.snapshot.path == "/home/mock")
        }
        #expect(s.fixture.app.mockRelease(call: MockCall.filesList))
        try await s.until { s.store.snapshot.path == "/home/mock/releases" && s.committed }
        #expect(turning().isEmpty)
        opens.forEach { $0.cancel() }
    }

    @Test func theFolderUnderThePointerIsReadAhead() async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        let lists = { s.fixture.app.mockCalls(call: MockCall.filesList) }
        let before = lists()
        table.hover(try s.index("logs"))
        table.hover(-1)
        table.hover(try s.index("notes.txt"))
        try await Task.sleep(for: .milliseconds(200))
        #expect(lists() == before)
        table.hover(try s.index("logs"))
        try await s.until { lists() == before + 1 }
        #expect(s.store.snapshot.path == "/home/mock" && s.store.selection.isEmpty)
    }

    private static let local = ["a.txt", "b"].map { FileManager.default.temporaryDirectory.appendingPathComponent("rokan-drop-\($0)") }
    private static let paths = local.map(\.path)

    private func files() -> DragInfo {
        DragInfo(Self.local.map { $0 as NSURL })
    }

    private func refused(_ s: Scene, _ info: DragInfo) throws {
        let logs = try s.index("logs")
        for (row, operation) in [(logs, NSTableView.DropOperation.on), (Int(s.store.snapshot.shown), .above)] {
            #expect(try s.validate(info, row: row, operation) == nil)
        }
        #expect(try !s.accept(info, row: logs))
        #expect(try !s.accept(info, row: -1))
    }

    private func dropsIntoTheDirectory(_ s: Scene, _ info: DragInfo, _ paths: [String] = paths) async throws {
        let place = try #require(s.place)
        let target = try #require(try s.validate(info, row: Int(s.store.snapshot.shown), .above))
        #expect(target == .init(place: place, into: nil, row: -1))
        #expect(try s.accept(info, row: target.row))
        try await s.calls([.upload(place, paths, nil)])
    }

    @Test(arguments: [("logs", true), ("notes.txt", true), ("current", true), ("logs", false), ("", false)])
    func dropTargetsOnlyFolders(name: String, on: Bool) async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        let info = files()
        defer { info.draggingPasteboard.releaseGlobally() }
        let place = try #require(s.place)
        #expect(try s.file("current").kind == .link)
        let row = name.isEmpty ? table.numberOfRows : try s.index(name)
        let folder = name == "logs" && on
        let into = folder ? try s.file("logs").id : nil
        let target = try #require(try s.validate(info, row: row, on ? .on : .above))
        #expect(target == .init(place: place, into: into, row: folder ? row : -1))
        #expect(try s.accept(info, row: target.row))
        try await s.calls([.upload(place, Self.paths, into)])
    }

    @Test func amongDrivesOnlyADriveTakesFiles() async throws {
        let (s, table, _) = try await Scene.make(windows: true)
        defer { s.close() }
        try await s.store.go(session: s.session, path: "/").get()
        try await s.until { s.committed && s.store.snapshot.path == "/" && s.store.snapshot.actionable }
        #expect(s.store.snapshot.windows)
        let info = files()
        defer { info.draggingPasteboard.releaseGlobally() }
        let place = try #require(s.place)
        let row = try #require((0..<table.numberOfRows).first { s.store.row(at: $0)?.kind == .folder })
        let drive = try #require(s.store.row(at: row)?.id)
        #expect(try s.validate(info, row: row, .on) == .init(place: place, into: drive, row: row))
        #expect(try s.validate(info, row: table.numberOfRows, .above) == nil)
    }

    @Test func aDropTargetTellsNormalisedNamesApart() {
        let place = FilesPlace(session: "a", dir: "/home/mock", visit: 1)
        let target = { (into: String?) in FileTable.Coordinator.DropTarget(place: place, into: into, row: 2) }
        #expect(target("caf\u{E9}") != target("cafe\u{301}"))
        #expect(target("caf\u{E9}") == target("caf\u{E9}"))
        #expect(target(nil) == target(nil))
        #expect(target(nil) != target("caf\u{E9}"))
    }

    @Test(arguments: ["internal", "offline", "invalid"]) func rejectedDropsDoNotBlockValidFiles(reason: String) async throws {
        let (s, table, _) = try await Scene.make()
        defer { s.close() }
        let info = files()
        defer { info.draggingPasteboard.releaseGlobally() }
        switch reason {
        case "internal":
            info.draggingSource = table
            try refused(s, info)
            info.draggingSource = nil
        case "offline":
            try await s.disconnect()
            try refused(s, info)
            try await s.reconnect()
        default:
            let infos = [DragInfo(["some text" as NSString]), DragInfo([try #require(URL(string: "https://example.com/a.png")) as NSURL])]
            defer { infos.forEach { $0.draggingPasteboard.releaseGlobally() } }
            try refused(s, infos[0])
            try refused(s, infos[1])
        }
        try await dropsIntoTheDirectory(s, info)
        let mixed = DragInfo([Self.local[0] as NSURL, "some text" as NSString])
        defer { mixed.draggingPasteboard.releaseGlobally() }
        try await dropsIntoTheDirectory(s, mixed, [Self.paths[0]])
    }

    @Test func resortingRejectsThePreviousDropTarget() async throws {
        let (s, _, _) = try await Scene.make()
        defer { s.close() }
        let info = files()
        defer { info.draggingPasteboard.releaseGlobally() }
        let row = try s.index("logs")
        #expect(try s.validate(info, row: row, .on)?.into == (try s.file("logs").id))
        #expect(await s.store.setSort(column: "name", ascending: false).message == nil)
        try await s.until { s.committed && s.store.row(at: row)?.name == "releases" }
        #expect(try !s.accept(info, row: row))
        let place = try #require(s.place)
        let releases = try s.file("releases").id
        let target = try #require(try s.validate(info, row: row, .on))
        #expect(target == .init(place: place, into: releases, row: row))
        #expect(try s.accept(info, row: target.row))
        try await s.calls([.upload(place, Self.paths, releases)])
    }

    private static let destination = FileManager.default.temporaryDirectory.appendingPathComponent("rokan-drag-\(UUID().uuidString)/notes 2.txt").path

    private func drag(_ s: Scene, row: Int) throws -> (any NSPasteboardWriting)? {
        try #require(s.coordinator).tableView(try #require(s.table), pasteboardWriterForRow: row)
    }

    private func promise(_ s: Scene, _ name: String) throws -> (provider: NSFilePromiseProvider, promise: FilePromise) {
        let provider = try #require(try drag(s, row: try s.index(name)) as? NSFilePromiseProvider)
        let promise = try #require(provider.delegate as? FilePromise)
        #expect(provider.userInfo as? FilePromise === promise)
        return (provider, promise)
    }

    private func kind(_ s: Scene, _ name: String) throws -> UTType {
        try #require(UTType(try promise(s, name).provider.fileType))
    }

    private func write(_ drag: (provider: NSFilePromiseProvider, promise: FilePromise), to path: String) -> Delivery {
        let delivery = Delivery()
        drag.promise.filePromiseProvider(drag.provider, writePromiseTo: URL(fileURLWithPath: path)) { error in
            delivery.onMain.append(Thread.isMainThread)
            delivery.results.append(error)
        }
        return delivery
    }

    @Test func dragPromisesKeepTheirKindAndOriginalSession() async throws {
        let (s, _, _) = try await Scene.make()
        defer { s.close() }
        for name in ["notes.txt", "logs", "deploy.sh", "current"] {
            let drag = try promise(s, name)
            #expect(drag.promise.filePromiseProvider(drag.provider, fileNameForType: drag.provider.fileType) == name)
        }
        let notes = try kind(s, "notes.txt")
        #expect(notes.conforms(to: .plainText) && notes.conforms(to: .data))
        #expect(try kind(s, "logs") == .folder)
        #expect(try kind(s, "deploy.sh").conforms(to: .data))
        #expect(try kind(s, "current").conforms(to: .data))
        #expect(s.actions.calls.isEmpty)

        let place = try #require(s.place)
        let drag = try promise(s, "notes.txt")
        let other = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[1]).session
        try await s.until { s.committed }
        #expect(try s.file("notes.txt").id == "notes.txt")
        #expect(s.place?.session == other && place.session == s.session, "Switch sessions after creating the promise")
        let delivery = write(drag, to: Self.destination)
        try await s.calls([.promise(place, "notes.txt", Self.destination)])
        try await s.until { delivery.results.count == 1 }
    }

    @Test func aPromiseOutlivesItsTable() async throws {
        weak var coordinator: FileTable.Coordinator?
        weak var table: FileTableView?
        let (fixture, actions, place, provider) = try await { () async throws -> (Fixture, RecordingActions, FilesPlace, NSFilePromiseProvider) in
            let s: Scene
            (s, table, coordinator) = try await Scene.make()
            let provider = try promise(s, "notes.txt").provider
            s.frame.contentView = nil
            s.frame.close()
            return (s.fixture, s.actions, try #require(s.place), provider)
        }()
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { coordinator == nil && table == nil }
        let delivery = write((provider, try #require(provider.delegate as? FilePromise)), to: Self.destination)
        try await fixture.waitUntil { delivery.results.count == 1 }
        #expect(actions.calls == [.promise(place, "notes.txt", Self.destination)])
    }

    @Test(arguments: [false, true]) func lockInvalidatesPromise(unseen: Bool) async throws {
        let (s, _, _) = try await Scene.make()
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        let drag = try promise(s, "notes.txt")
        if unseen {
            s.fixture.lockUnseen()
        } else {
            await s.fixture.model.lockApp()
            try await s.until { s.fixture.model.lock.locked }
            await s.fixture.model.unlock(password: "pw")
            try await s.until { !s.fixture.model.lock.locked }
        }
        let delivery = write(drag, to: Self.destination)
        try await s.until { delivery.results.count == 1 }
        #expect((delivery.results[0] as? CocoaError)?.code == .userCancelled)
        #expect(s.fixture.model.lock.locked == unseen)
        try await Task.sleep(for: .milliseconds(50))
        #expect(s.actions.calls.isEmpty)
    }

    @Test func aPromiseReportsItsResultOnce() async throws {
        let (s, _, _) = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.place)
        s.actions.holding = true
        for expected in [nil, CocoaError(.fileWriteNoPermission)] {
            s.actions.promised = expected
            s.actions.held = nil
            let delivery = write(try promise(s, "notes.txt"), to: Self.destination)
            #expect(delivery.results.isEmpty)
            try await s.until { s.actions.held != nil }
            try await s.calls([.promise(place, "notes.txt", Self.destination)])
            #expect(delivery.results.isEmpty)
            try #require(s.actions.held).resume()
            try await s.until { !delivery.results.isEmpty }
            await Task { @MainActor in }.value
            #expect(delivery.results.count == 1)
            #expect(delivery.results.first.flatMap { $0 }.map { $0 as NSError } == expected.map { $0 as NSError })
            #expect(delivery.onMain == [true])
        }
    }
}
