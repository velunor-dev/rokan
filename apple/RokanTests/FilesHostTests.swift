// Hosted files panel tests cover navigation, focus, transfers and external edits over the showcase mock.
// Rows can appear before the table joins its window. Requesting focus then can clear the first responder.
// Find text fields by view identifier because their accessibility cells lack it. In the inactive host, send
// presses directly and queue mouse-up first so tracking can consume it. Allow display ticks before asserting that nothing changed.
// The editor records opens and mock transfers write no bytes. Drags use DragInfo or invoke the promise directly.
// shortcut: no test here double-clicks a row: the host app is never active, so no window is key (makeKey changes
// nothing) and NSTableView ignores a synthesized left press however it is sent (its own mouseDown, window.sendEvent,
// NSApp.sendEvent or queued): no selection, clickedRow -1, the queued mouse-up never read. The package's FileTableTests
// check the doubleAction selector and the shared open path, not clickedRow; a real double click is on the manual
// checklist, and a UI test (XCUIElement.doubleClick) can send one when that path needs proof.
@testable import Rokan
import AppKit
import QuartzCore
import RokanCore
import RokanKit
import RokanTerminal
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct FilesHostTests {
    static let rows = ["logs", "releases", "app.sock", "backup.tar.gz", "current", "deploy.sh", "notes.txt"]
    static let height: UInt32 = 440

    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow
        let host: String
        let editor: RecordingEditor

        static func make() async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            let editor = RecordingEditor()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, editor: editor)
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 1500, height: 800))
            let host = Fixture.Showcase.hosts[0]
            let scene = Scene(
                fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window, host: host, editor: editor
            )
            try await scene.until { stores.hosts.snapshot.total == Fixture.Showcase.total }
            let slots = [
                PanelSlot(id: "hosts", dock: .leading), PanelSlot(id: "files", dock: .bottom), PanelSlot(id: "transfers", dock: .bottom),
            ]
            var layout = settled(stored: nil, panels: slots)
            layout.bottom.size = FilesHostTests.height
            let written = await fixture.model.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout))
            #expect(written.message == nil)
            let session = stores.sessions.connect(connection: host)
            try await scene.until { scene.connected(session) && stores.files.session == session }
            fixture.model.page = .terminal
            try await scene.until {
                controller.state.dockAuto["terminal"] == []
                    && abs(scene.bottom - CGFloat(FilesHostTests.height) * CGFloat(fixture.model.settings.theme.metrics.scale)) < 1
                    && scene.terminal().map { window.firstResponder === $0 } == true
            }
            try await scene.until {
                stores.files.snapshot.status == .ready && stores.files.snapshot.path == "/home/mock"
                    && scene.table()?.numberOfRows == FilesHostTests.rows.count && scene.table()?.window === window
            }
            return scene
        }

        var settings: SettingsStore { fixture.model.settings }
        var files: FilesStore { stores.files }
        var transfers: TransfersStore { stores.transfers }
        var model: FilesPanelModel { controller.state.files }
        var opens: UInt32 { fixture.app.mockCalls(call: MockCall.openFiles) }

        func connected(_ session: String) -> Bool {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected
        }

        var bottom: CGFloat {
            AX.frame("dock-bottom", in: window).map {
                $0.maxY - window.frame.minY - CGFloat(fixture.model.settings.theme.metrics.h24)
            } ?? -1
        }

        func summary() -> String {
            AX.find("dock-bottom-summary", in: window).map { [AX.name($0), AX.value($0)].first { !$0.isEmpty } ?? "" } ?? ""
        }

        func terminal() -> TerminalView? { window.terminal() }

        func table() -> FileTableView? {
            model.table as? FileTableView
        }

        func row(of id: String) -> Int? {
            (0..<Int(files.snapshot.shown)).first { files.row(at: $0)?.id == id }
        }

        func row(named name: String) -> Int? {
            (0..<Int(files.snapshot.shown)).first { files.row(at: $0)?.name == name }
        }

        func views(_ id: String) -> [NSView] { window.shown(id) }

        func field(_ id: String) -> NSTextField? {
            views(id).lazy.compactMap { $0 as? NSTextField }.first
        }

        func editing(_ id: String, holding text: String) -> Bool {
            guard let editor = field(id)?.currentEditor() as? NSTextView else { return false }
            return window.firstResponder === editor && editor.string == text
        }

        func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = []) {
            window.send(characters, keyCode: keyCode, modifiers: modifiers)
        }

        func type(_ digits: String) { window.type(digits) }

        func mouse(_ type: NSEvent.EventType, at point: NSPoint) -> NSEvent {
            NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
                pressure: type == .leftMouseDown ? 1 : 0
            )!
        }

        func click(_ view: NSView) {
            let point = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
            NSApp.postEvent(mouse(.leftMouseUp, at: point), atStart: false)
            view.mouseDown(with: mouse(.leftMouseDown, at: point))
        }

        func menu(on name: String, choose identifier: String, sourceLocation: SourceLocation = #_sourceLocation) async throws {
            let table = try #require(table(), sourceLocation: sourceLocation)
            try await until({ !views("file-\(name)").isEmpty }, sourceLocation: sourceLocation)
            let label = try #require(views("file-\(name)").first, sourceLocation: sourceLocation)
            let event = mouse(.rightMouseDown, at: label.convert(NSPoint(x: label.bounds.midX, y: label.bounds.midY), to: nil))
            table.rightMouseDown(with: event)
            try await until({ window.menuRows.contains { AX.identifier($0) == identifier } }, sourceLocation: sourceLocation)
            AX.press(try #require(window.menuRows.first { AX.identifier($0) == identifier }))
            try await until({ window.actionMenu == nil }, sourceLocation: sourceLocation)
        }

        func go(_ path: String, sourceLocation: SourceLocation = #_sourceLocation) async throws {
            AX.press(try await element("files-edit-path"))
            try await until({ field("files-path")?.isEditable == true }, sourceLocation: sourceLocation)
            let input = try #require(field("files-path"), sourceLocation: sourceLocation)
            click(input)
            try await until(
                { input.currentEditor() != nil && window.firstResponder === input.currentEditor() }, sourceLocation: sourceLocation
            )
            let editor = try #require(input.currentEditor() as? NSTextView, sourceLocation: sourceLocation)
            editor.selectAll(nil)
            editor.insertText(path, replacementRange: NSRange(location: NSNotFound, length: 0))
            try await until({ model.pathDraft == path }, sourceLocation: sourceLocation)
            key("\r", keyCode: 36)
        }
    }

    @Test func aCollapsedPanelDoesNotOpenASession() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        AX.press(try await s.element("dock-bottom-collapse"))
        try await s.until { s.settings.layouts["terminal"]?.bottom.collapsed == true && s.summary() == "/home/mock" }
        let before = s.opens
        let second = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        try await s.until { s.connected(second) && s.files.session == second && s.summary().isEmpty }
        try await s.frames(3)
        #expect(s.opens == before)
        #expect(s.summary().isEmpty)
        #expect(AX.find("files-table", in: s.window) == nil)

        AX.press(try await s.element("dock-bottom-collapse"))
        try await s.until { s.opens == before + 1 && s.files.session == second && AX.find("files-level-/home/mock", in: s.window) != nil }
        AX.press(try await s.element("dock-bottom-collapse"))
        try await s.until { s.settings.layouts["terminal"]?.bottom.collapsed == true && s.summary() == "/home/mock" }
        #expect(s.opens == before + 1)
    }

    @Test func thePathFieldNavigatesOnReturn() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.go("logs")
        try await s.until {
            !s.views("file-app.log").isEmpty && s.files.snapshot.path == "/home/mock/logs" && s.field("files-path") == nil
        }
        #expect(s.model.pathDraft == nil)
        AX.press(try await s.element("files-edit-path"))
        try await s.until { s.field("files-path")?.currentEditor() != nil }
        s.type("1")
        try await s.until { s.model.pathDraft != "/home/mock/logs" }
        s.key("\u{1b}", keyCode: 53)
        try await s.until { s.model.pathDraft == nil && s.field("files-path") == nil }
        #expect(s.files.snapshot.path == "/home/mock/logs")
    }

    @Test func theNameBarTakesFocusAndEscapeReturnsItToTheTable() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try #require(s.table())
        table.selectRowIndexes([try #require(s.row(of: "notes.txt"))], byExtendingSelection: false)
        try await s.until { s.files.selection == ["notes.txt"] }
        #expect(s.window.makeFirstResponder(table))
        s.key("\r", keyCode: 36)
        try await s.until { s.editing("files-name", holding: "notes.txt") }
        s.key("\u{1b}", keyCode: 53)
        try await s.until { s.window.firstResponder === table && s.model.naming == nil && s.field("files-name") == nil }
        s.key("\r", keyCode: 36)
        try await s.until { s.editing("files-name", holding: "notes.txt") }

        AX.press(try await s.element("files-new-folder"))
        try await s.until { s.model.naming != nil && s.model.naming?.row == nil && s.editing("files-name", holding: "") }
        s.type("12")
        try await s.until { s.model.nameDraft == "12" }
        s.key("\r", keyCode: 36)
        try await s.until { s.model.naming == nil && s.files.selection == ["12"] && !s.views("file-12").isEmpty }
        let row = try #require(s.row(of: "12"))
        try await s.until { table.selectedRowIndexes == IndexSet(integer: row) }
        #expect(s.window.firstResponder === table)
    }

    @Test func aFileOpenedFromTheMenuGoesToTheEditorAndBack() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let app = s.fixture.app
        let attempts = app.mockTransfers()
        try await s.menu(on: "notes.txt", choose: "files-menu-open-external")
        try await s.until { app.mockTransfers() == attempts + 1 && s.transfers.snapshot.total == 1 }
        let download = try #require(s.transfers.pages(nil).first)
        #expect(download.direction == .download && download.connection == s.host)
        #expect(s.transfers.remotePath(download.id) == "/home/mock/notes.txt")
        let copy = s.transfers.localPath(download.id)
        #expect(app.mockLocal(path: copy, size: 12))
        #expect(app.mockTransferStep(index: attempts, step: .done))
        try await s.until { s.editor.opened.count == 1 }
        #expect(s.editor.opened.first?.path == copy)
        #expect(s.editor.opened.first?.app == "")

        #expect(app.mockLocal(path: copy, size: 20))
        await app.transfers().checkEdits()
        try await Task.sleep(for: .milliseconds(1100))
        await app.transfers().checkEdits()
        let back = { s.transfers.allRows.first { $0.direction == .upload } }
        try await s.until { back() != nil && app.mockTransfers() == attempts + 2 }
        let upload = try #require(back())
        #expect(s.transfers.remotePath(upload.id) == "/home/mock/notes.txt")
        #expect(upload.connection == s.host)

        let presenter = try #require(s.delegate.conflictPresenter)
        #expect(app.mockPut(connection: s.host, path: "/home/mock/notes.txt", entry: .file(size: 99, modified: 1, mode: 0o644)))
        #expect(app.mockTransferStep(index: attempts + 1, step: .exists))
        try await s.until { presenter.sheet?.sheetParent === s.window }
        let sheet = try #require(presenter.sheet)
        #expect(s.window.attachedSheet === sheet)
        let title = try await s.element("transfers-conflict-title", in: sheet)
        #expect([AX.name(title), AX.value(title)].contains(L("ui-transfers-conflict-changed")))
        AX.press(try await s.element("transfers-conflict-skip", in: sheet))
        try await s.until { presenter.sheet == nil && s.window.attachedSheet == nil && s.transfers.snapshot.conflictCount == 0 }
    }

    @Test func aDropOnAFolderRowUploadsIntoIt() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let names = ["a.txt", "b.txt"]
        let local = names.map { FileManager.default.temporaryDirectory.appending(path: "rokan-files-host-drop/\($0)") }
        for url in local { #expect(s.fixture.app.mockLocal(path: url.path, size: 4)) }
        let info = DragInfo(local.map { $0 as NSURL })
        defer { info.draggingPasteboard.releaseGlobally() }
        let table = try #require(s.table())
        let coordinator = try #require(table.dataSource as? FileTable.Coordinator)
        let place = try #require(s.files.place)
        let row = try #require(s.row(named: "logs"))
        let logs = try #require(s.files.row(at: row)).id
        #expect(coordinator.tableView(table, validateDrop: info, proposedRow: row, proposedDropOperation: .on) == .copy)
        #expect(coordinator.dropTarget(info, row: row, operation: .on) == .init(place: place, into: logs, row: row))
        #expect(coordinator.tableView(table, acceptDrop: info, row: row, dropOperation: .on))
        let uploads = { s.transfers.allRows.filter { $0.direction == .upload } }
        try await s.until { uploads().count == 2 }
        #expect(uploads().map { s.transfers.remotePath($0.id) }.sorted() == names.map { "/home/mock/logs/\($0)" })
        #expect(uploads().allSatisfy { $0.connection == s.host })
    }

    @Test func aDraggedRowDownloadsToThePromisedPath() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try #require(s.table())
        let coordinator = try #require(table.dataSource as? FileTable.Coordinator)
        let row = try #require(s.row(named: "notes.txt"))
        let provider = try #require(coordinator.tableView(table, pasteboardWriterForRow: row) as? NSFilePromiseProvider)
        let promise = try #require(provider.delegate as? FilePromise)
        let folder = FileManager.default.temporaryDirectory.appending(path: "rokan-files-host-drag-\(UUID().uuidString)")
        let destination = folder.appending(path: "notes 2.txt").path
        let before = Set(s.transfers.allRows.map(\.id))
        let attempts = s.fixture.app.mockTransfers()
        let added = { s.transfers.allRows.filter { !before.contains($0.id) } }
        let delivered = Box<[(any Error)?]>([])
        promise.filePromiseProvider(provider, writePromiseTo: URL(fileURLWithPath: destination)) { delivered.value.append($0) }
        try await s.until { s.fixture.app.mockTransfers() == attempts + 1 && added().count == 1 }
        let download = try #require(added().first)
        #expect(download.direction == .download && download.connection == s.host)
        #expect(s.transfers.localPath(download.id) == destination)
        #expect(s.transfers.remotePath(download.id) == "/home/mock/notes.txt")

        #expect(s.fixture.app.mockTransferStep(index: attempts, step: .started(total: 100, offset: 0)))
        try await s.until { added().first?.state == .running }
        try await s.frames(2)
        #expect(delivered.value.isEmpty)

        #expect(s.fixture.app.mockTransferStep(index: attempts, step: .done))
        try await s.until { delivered.value.count == 1 }
        try await s.frames(2)
        #expect(delivered.value.count == 1)
        #expect(delivered.value.first.map { $0 == nil } == true)
    }
}
