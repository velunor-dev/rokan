// Hosted tests of transfer progress, conflicts and quitting with pending work. Use private pasteboards,
// temporary paths and service doubles, and keep termination replies inside the fixture.
// Wait for each attempt before queuing the next so mock indices follow enqueue order. A stale progress sample
// can arrive after a step. SwiftUI exposes no default button cell for the conflict sheet, so allow shortcuts
// to register before testing its default action with Return.
@testable import Rokan
import AppKit
import QuartzCore
import RokanCore
import RokanKit
import RokanTerminal
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct TransfersHostTests {
    static let downloads = FileManager.default.temporaryDirectory.appending(path: "rokan-transfers-host-tests").path

    @MainActor struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow
        let board: NSPasteboard

        static func make(status: (any StatusHost)? = nil) async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            var undo: [@MainActor () -> Void] = [{ fixture.model.shutdown() }]
            do {
                return try await present(fixture, status: status, undo: &undo)
            } catch {
                undo.reversed().forEach { $0() }
                throw error
            }
        }

        private static func present(
            _ fixture: Fixture, status: (any StatusHost)?,
            undo: inout [@MainActor () -> Void]
        ) async throws -> Scene {
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let board = NSPasteboard(name: NSPasteboard.Name("rokan-test-\(UUID().uuidString)"))
            undo.append { board.releaseGlobally() }
            let delegate = AppDelegate()
            delegate.present(
                fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, pasteboard: board.name, picker: PickerDouble(nil),
                revealer: RecordingRevealer(), downloads: TransfersHostTests.downloads, status: status
            )
            undo.append { withExtendedLifetime(delegate) { delegate.windowController?.window?.close() } }
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            undo.append { AX.enable(false) }
            window.setContentSize(NSSize(width: 1500, height: 800))
            let scene = Scene(fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window, board: board)
            try await scene.until { stores.hosts.snapshot.total == Fixture.Showcase.total }
            let slots = [
                PanelSlot(id: "hosts", dock: .leading), PanelSlot(id: "files", dock: .bottom), PanelSlot(id: "transfers", dock: .bottom),
            ]
            var layout = settled(stored: nil, panels: slots)
            layout.bottom.size = 440
            let written = await fixture.model.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout))
            #expect(written.message == nil)
            let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
            try await scene.until { scene.connected(session) && stores.files.session == session }
            fixture.model.page = .terminal
            try await scene.until {
                controller.state.dockAuto["terminal"] == [] && scene.terminal().map { window.firstResponder === $0 } == true
            }
            try await scene.until {
                stores.files.snapshot.status == .ready && stores.files.snapshot.path == "/home/mock" && stores.files.snapshot.shown > 0
            }
            return scene
        }

        func close() {
            window.endSheets()
            window.close()
            AX.enable(false)
            board.releaseGlobally()
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }

        var transfers: TransfersStore { stores.transfers }

        func connected(_ session: String) -> Bool {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected
        }

        func row(_ id: String) -> TransferRow? {
            transfers.row(id)
        }

        func views(_ id: String, in target: NSWindow? = nil) -> [NSView] { (target ?? window).shown(id) }

        func terminal() -> TerminalView? { window.terminal() }

        func table(_ id: String) -> TransferTableView? {
            views(id).lazy.compactMap { $0 as? TransferTableView }.first
        }

        func index(of id: String, in table: TransferTableView) -> Int? {
            let coordinator = table.delegate as? TransferTable.Coordinator
            return (0..<table.numberOfRows).first { coordinator?.transfer(at: $0)?.id == id }
        }

        func progress(of id: String, in table: TransferTableView) -> String? {
            guard let row = index(of: id, in: table) else { return nil }
            let column = table.column(withIdentifier: NSUserInterfaceItemIdentifier("progress"))
            guard column >= 0, let cell = table.view(atColumn: column, row: row, makeIfNecessary: false) as? TransferProgressCell
            else { return nil }
            return cell.accessibilityValue().map { "\($0)" }
        }

        func question(on parent: NSWindow) -> NSWindow? {
            parent.attachedSheet.flatMap { AX.find("quit-busy-confirm", in: $0) == nil ? nil : $0 }
        }

        @discardableResult func key(
            _ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [], in target: NSWindow? = nil
        ) -> Bool {
            (target ?? window).send(characters, keyCode: keyCode, modifiers: modifiers)
        }

        func download(_ name: String, starts: Bool = true, sourceLocation: SourceLocation = #_sourceLocation) async throws -> String {
            let files = stores.files
            let place = try #require(files.place, sourceLocation: sourceLocation)
            let file = try #require(
                (0..<Int(files.snapshot.shown)).lazy.compactMap { files.row(at: $0) }.first { $0.name == name }, sourceLocation: sourceLocation
            )
            let before = Set(transfers.allRows.map(\.id))
            let attempts = fixture.app.mockTransfers()
            let result = await transfers.download(at: place, rows: [file.id], to: TransfersHostTests.downloads)
            #expect(result.message == nil, sourceLocation: sourceLocation)
            if starts { try await until({ fixture.app.mockTransfers() == attempts + 1 }, sourceLocation: sourceLocation) }
            return try #require(transfers.allRows.first { !before.contains($0.id) }, sourceLocation: sourceLocation).id
        }

        func start(_ name: String, at percent: UInt32, sourceLocation: SourceLocation = #_sourceLocation) async throws -> String {
            let id = try await download(name, sourceLocation: sourceLocation)
            let attempt = fixture.app.mockTransfers() - 1
            #expect(
                fixture.app.mockTransferStep(index: attempt, step: .started(total: 100, offset: UInt64(percent))),
                sourceLocation: sourceLocation
            )
            try await until({ row(id)?.percent == percent && row(id)?.state == .running }, sourceLocation: sourceLocation)
            return id
        }

        func queued(sourceLocation: SourceLocation = #_sourceLocation) async throws -> String {
            let limited = await transfers.setParallel(1)
            #expect(limited.message == nil, sourceLocation: sourceLocation)
            _ = try await download("notes.txt", sourceLocation: sourceLocation)
            let id = try await download("deploy.sh", starts: false, sourceLocation: sourceLocation)
            try await until({ row(id)?.state == .queued }, sourceLocation: sourceLocation)
            #expect(fixture.app.mockTransfers() == 1, sourceLocation: sourceLocation)
            return id
        }
    }

    @Test func aTickLeavesAnOpenMenuAlone() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let clicked = try await s.start("notes.txt", at: 10)
        let other = try await s.start("deploy.sh", at: 20)
        AX.press(try await s.element("nav-transfers"))
        AX.press(try await s.element("popover-transfers-view-all"))
        try await s.until { s.fixture.model.page == .transfers && s.table("transfers-table") != nil }
        let table = try #require(s.table("transfers-table"))
        s.transfers.selection = other
        try await s.until {
            s.index(of: other, in: table).map { table.selectedRow == $0 } == true && s.controller.state.dockAuto["transfers"] == []
                && s.controller.state.liveDocks["transfers"]?.contains(.trailing) == true
        }
        try await s.frames(2)
        let row = try #require(s.index(of: clicked, in: table))
        let rect = table.rect(ofRow: row)
        let point = table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
        let event = NSEvent.mouseEvent(
            with: .rightMouseDown, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: s.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 0
        )!
        table.rightMouseDown(with: event)
        try await s.until { s.window.actionMenu != nil }
        let menu = try #require(s.window.actionMenu)
        let items = s.window.menuRows.map(AX.identifier)
        #expect(items.contains("transfers-menu-pause"))
        try await s.frames(4)
        #expect(s.window.actionMenu === menu, "closed before the tick")

        #expect(s.fixture.app.mockTransferStep(index: 1, step: .progress(moved: 50, total: 100)))
        try await s.until { s.row(other)?.percent == 50 && s.progress(of: other, in: table)?.contains("50%") == true }
        #expect(s.window.actionMenu === menu)
        #expect(s.window.menuRows.map(AX.identifier) == items)
        #expect(s.progress(of: clicked, in: table)?.contains("10%") == true)

        AX.press(try #require(s.window.menuRows.first { AX.identifier($0) == "transfers-menu-pause" }))
        try await s.until { s.window.actionMenu == nil }
        try await s.until { s.row(clicked)?.state == .paused }
        #expect(s.row(other)?.state == .running)
    }

    @Test func aConflictAsksOnItsOwnAndReturnDefers() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let presenter = try #require(s.delegate.conflictPresenter)
        let id = try await s.download("notes.txt")
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .exists))
        try await s.until { presenter.sheet?.sheetParent === s.window && s.row(id)?.state == .waiting }
        let sheet = try #require(presenter.sheet)
        #expect(s.window.attachedSheet === sheet)
        _ = try await s.element("sheet-transfers-conflict", in: sheet)
        _ = try await s.element("transfers-conflict-host", in: sheet)
        _ = try await s.element("transfers-conflict-skip", in: sheet)
        _ = try await s.element("transfers-conflict-overwrite", in: sheet)
        try await s.frames(2, in: sheet)
        s.key("\r", keyCode: 36, in: sheet)
        try await s.until { presenter.sheet == nil && s.window.attachedSheet == nil }
        #expect(s.row(id)?.state == .waiting)
        s.transfers.showConflict(for: id)
        try await s.until { presenter.sheet != nil }
        let reopened = try #require(presenter.sheet)
        AX.press(try await s.element("transfers-conflict-skip", in: reopened))
        try await s.until { presenter.sheet == nil && s.transfers.snapshot.conflictCount == 0 }
        try await s.until { s.row(id)?.state == .done }
        #expect(s.row(id)?.note == labelCount(id: "transfer-note-skipped", n: 1))
        s.transfers.selection = id
        #expect(s.transfers.detail?.skipped == ["notes.txt"])
        try await s.frames(3)
        #expect(s.fixture.app.mockTransfers() == 1)
    }

    @Test func quittingWithUnfinishedTransfersAsksOnce() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let parallel = s.transfers.snapshot.parallel
        let waiting = try await s.queued()
        let queue = { s.transfers.allRows.map { "\($0.id) \($0.state)" } }
        let before = queue()
        #expect(s.row(waiting)?.state == .queued)
        #expect(s.transfers.snapshot.unfinished == 2)
        var replies: [Bool] = []
        #expect(s.delegate.terminate { replies.append($0) } == .terminateLater)
        try await s.until { s.question(on: s.window) != nil }
        let alert = try #require(s.question(on: s.window))
        let message = try #require(s.fixture.app.tray().state().quitSummary)
        let messages = AX.texts(in: alert)
        #expect(messages.contains(message))
        #expect(s.delegate.terminate { replies.append($0) } == .terminateCancel)
        try await s.frames(3)
        #expect(replies.isEmpty)
        #expect(s.window.attachedSheet === alert && alert.attachedSheet == nil)

        AX.press(try #require(AX.find("quit-busy-cancel", in: alert)))
        try await s.until { replies == [false] && s.window.attachedSheet == nil }
        try await s.frames(3)
        #expect(replies == [false])
        #expect(s.window.isVisible)
        #expect(queue() == before)
        let restored = await s.transfers.setParallel(parallel)
        #expect(restored.message == nil)
    }

    @Test func quittingFromAMinimisedWindowBringsTheQuestionForward() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.download("notes.txt")
        s.window.miniaturize(nil)
        try await s.until { s.window.isMiniaturized }
        var replies: [Bool] = []
        #expect(s.delegate.terminate { replies.append($0) } == .terminateLater)
        try await s.until { !s.window.isMiniaturized && s.question(on: s.window) != nil }
        #expect(s.window.isVisible)
        AX.press(try #require(AX.find("quit-busy-cancel", in: s.question(on: s.window))))
        try await s.until { replies == [false] && s.window.attachedSheet == nil }
    }

    @Test func quittingDuringAnImportAsksAfterItSettles() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let importer = s.stores.importer
        try await importer.begin().get()
        let path = try #require(importer.snapshot.sources.first { $0.kind == .sshConfig }?.path)
        try await importer.read(kind: .sshConfig, path: path).get()
        #expect(importer.snapshot.step == .preview)
        let parallel = s.transfers.snapshot.parallel
        let waiting = try await s.queued()
        let entered = try s.fixture.holdNext(MockCall.commitImport)
        defer { _ = s.fixture.app.mockRelease(call: MockCall.commitImport) }
        let commit = Task { await importer.commit(target: .keep, using: AnsweringConfirmer(false)) { true } }
        try await s.until { importer.busy && s.fixture.app.mockCalls(call: MockCall.commitImport) > entered }

        #expect(s.row(waiting)?.state == .queued)
        var replies: [Bool] = []
        #expect(s.delegate.terminate { replies.append($0) } == .terminateLater)
        try await s.frames(3)
        #expect(s.window.attachedSheet == nil)
        #expect(replies.isEmpty)
        #expect(s.fixture.app.mockRelease(call: MockCall.commitImport))
        try await s.until { !importer.busy && importer.snapshot.step == .done }
        await commit.value
        #expect(importer.error == nil)
        try await s.until { s.question(on: s.window) != nil }
        #expect(replies.isEmpty)
        AX.press(try #require(AX.find("quit-busy-confirm", in: s.question(on: s.window))))
        try await s.until { replies == [true] && s.window.attachedSheet == nil }
        let restored = await s.transfers.setParallel(parallel)
        #expect(restored.message == nil)
    }

    @Test func aConflictSheetStaysUnderTheQuitQuestion() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let presenter = try #require(s.delegate.conflictPresenter)
        let id = try await s.download("notes.txt")
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .exists))
        try await s.until { presenter.sheet?.sheetParent === s.window }
        let sheet = try #require(presenter.sheet)
        _ = try await s.element("transfers-conflict-skip", in: sheet)
        var replies: [Bool] = []
        #expect(s.delegate.terminate { replies.append($0) } == .terminateLater)
        try await s.until { s.question(on: sheet) != nil }
        let alert = try #require(s.question(on: sheet))
        #expect(alert.sheetParent === sheet)

        s.transfers.remove(id)
        try await s.until { s.transfers.snapshot.conflictCount == 0 && s.row(id) == nil }
        try await s.frames(3)
        #expect(presenter.sheet === sheet && s.window.attachedSheet === sheet && sheet.attachedSheet === alert)

        AX.press(try #require(AX.find("quit-busy-cancel", in: alert)))
        try await s.until { replies == [false] && presenter.sheet == nil && s.window.attachedSheet == nil }
    }

    @Test func closingTheWindowWithUnfinishedTransfersHides() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let id = try await s.download("notes.txt")
        s.window.performClose(nil)
        #expect(!s.window.isVisible)
        #expect(s.delegate.mainWindowHidden)
        #expect(s.question(on: s.window) == nil && s.delegate.gate?.pending == false)
        #expect(s.row(id) != nil && s.transfers.snapshot.unfinished == 1)
    }

    @Test func transferNoticeRaisesTransfersPage() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let place = try #require(s.stores.files.place)
        let files = s.stores.files
        let file = try #require((0..<Int(files.snapshot.shown)).compactMap { files.row(at: $0) }.first { $0.name == "notes.txt" })
        let edit = Task { await s.transfers.edit(at: place, row: file.id) }
        try await s.until { s.fixture.app.mockTransfers() == 1 && s.transfers.snapshot.total > 0 }
        let copy = s.transfers.localPath(try #require(s.transfers.pages(nil).first).id)
        #expect(s.fixture.app.mockLocal(path: copy, size: 12))
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        _ = try await edit.value.get()
        #expect(s.fixture.app.mockLocal(path: copy, size: 20))
        let transfers = s.fixture.app.transfers()
        await transfers.checkEdits()
        try await Task.sleep(for: .milliseconds(1100))
        await transfers.checkEdits()
        try await s.until { s.fixture.app.mockTransfers() == 2 }
        #expect(s.fixture.app.mockTransferStep(index: 1, step: .failed))
        try await s.until { !s.transfers.snapshot.alerts.isEmpty }
        let id = try #require(s.transfers.snapshot.alerts.first).id
        s.window.performClose(nil)
        #expect(!s.window.isVisible)
        s.delegate.openNotice(id)
        #expect(s.window.isVisible && !s.delegate.mainWindowHidden)
        #expect(s.fixture.model.page == .transfers)
    }
}
