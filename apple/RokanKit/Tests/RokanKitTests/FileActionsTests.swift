// Tests file actions with picker and editor doubles, a private pasteboard and temporary paths.
// Bound promise waits and release held confirmations and pickers on every exit so failures cannot hang the suite.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct FileActionsTests {
    private let s: Scene
    private var place: FilesPlace { s.place }
    private var revision: UInt64 { s.files.snapshot.revision }
    private var session: String { place.session }

    init() async throws { s = try await Scene() }

    @MainActor private final class Scene {
        let place: FilesPlace
        let fixture: Fixture
        let stores: Stores
        let window = WindowState()
        let confirmer = AnsweringConfirmer(true)
        let picker = PickerDouble(nil)
        let editor = RecordingEditor()
        let downloads = "/tmp/rokan-downloads"
        let board = NSPasteboard.Name("rokan-test-\(UUID().uuidString)")
        let local = FileManager.default.temporaryDirectory.appending(path: "rokan-file-actions-tests").path

        init() async throws {
            let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
            self.fixture = fixture
            self.stores = stores
            try await fixture.model.settings.setFileOpener(.external)
            place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        }

        isolated deinit { fixture.model.shutdown() }

        var files: FilesStore { stores.files }
        var queue: [TransferRow] { stores.transfers.allRows }
        var model: FilesPanelModel { window.files }
        var app: RokanCore.App { fixture.app }

        var actions: FileActions {
            FileActions(
                store: stores.files, model: window.files, status: window.filesStatus, confirmer: confirmer,
                transfers: stores.transfers, picker: picker, downloads: downloads, settings: fixture.model.settings,
                editor: editor, documents: stores.documents, presenter: nil, app: fixture.model, pasteboard: SystemPasteboard(name: board)
            )
        }

        func mode(_ name: String, on session: String) -> String? {
            files.files.rows(session: session, offset: 0, limit: 100).rows.first { $0.name == name }?.modeText
        }

        func open(
            _ name: String, at place: FilesPlace, ending step: MockTransferStep, meanwhile: () async -> Void = {}
        ) async throws {
            let index = app.mockTransfers()
            let actions = self.actions
            let open = Task { await actions.perform(.open, at: place, revision: files.snapshot.revision, rows: [(name, name)]) }
            try await fixture.waitUntil { app.mockTransfers() == index + 1 && queue.contains { $0.name == name } }
            await meanwhile()
            let row = try #require(queue.first { $0.name == name })
            #expect(row.direction == .download)
            #expect(app.mockLocal(path: stores.transfers.localPath(row.id), size: 12))
            #expect(app.mockTransferStep(index: index, step: step))
            await open.value
        }

        func listed(_ name: String, on session: String) -> Bool {
            files.files.locate(session: session, rows: [name]).indexes.first.flatMap { $0 } != nil
        }

        func commit(_ name: String) async {
            model.nameDraft = name
            await model.commitName(store: files)?()
        }

        func promise(_ name: String, at place: FilesPlace) throws -> Promised {
            Promised(actions, at: place, row: try fixture.fileID(files, named: name), to: "\(local)/promised/\(name)")
        }

        func row(to path: String) -> TransferRow? {
            queue.first { stores.transfers.localPath($0.id) == path }
        }
    }

    @MainActor private final class Promised {
        let path: String
        private(set) var returned = false
        private(set) var error: (any Error)?

        init(_ actions: FileActions, at place: FilesPlace, row: String, to path: String) {
            self.path = path
            Task {
                error = await actions.promise(at: place, row: row, to: path)
                returned = true
            }
        }
    }

    private func seededStatus() -> PickStatus {
        let status = s.window.filesStatus
        status.finish(status.start(), error: "seeded")
        return status
    }

    private func enterLogs() async throws {
        #expect(await s.files.go(session: session, path: "/home/mock/logs").message == nil)
        try await s.fixture.waitUntil { s.files.snapshot.path == "/home/mock/logs" && s.files.snapshot.status == .ready }
    }

    private func rows(_ names: String...) -> [(id: String, name: String)] { names.map { ($0, $0) } }

    @Test func menuItemsAreRustsWithTitles() async throws {
        let titles = { (menu: NSMenu) in menu.items.map { $0.isSeparatorItem ? "-" : $0.title } }
        let identifiers = { (menu: NSMenu) in menu.items.map { $0.identifier?.rawValue ?? "-" } }
        let enabled = { (menu: NSMenu) in menu.items.filter { !$0.isSeparatorItem }.map(\.isEnabled) }
        let keys = ["open", "open-built-in", "download", "copy-path", "rename", "move", "permissions", "delete", "-", "new-folder", "upload", "refresh"]
        let labels = [
            L("ui-files-action-open"), L("ui-files-action-open-built-in"), L("ui-files-download"), L("ui-files-copy-path"),
            L("ui-files-action-rename"),
            L("ui-files-move"), L("ui-files-permissions"), L("ui-delete"), "-", L("ui-files-new-folder"),
            L("ui-files-upload"), L("ui-files-refresh"),
        ]
        for names in [["logs"], ["notes.txt"], []] {
            let menu = try #require(s.actions.menu(at: place, revision: revision, rows: names.map { ($0, $0) }))
            let count = names.isEmpty ? 3 : keys.count
            let ids = keys.suffix(count).map { $0 == "-" ? "-" : "files-menu-" + $0 }
            #expect(titles(menu) == Array(labels.suffix(count)), "Titles for \(names)")
            #expect(identifiers(menu) == ids, "Identifiers for \(names)")
            #expect(enabled(menu) == (names.isEmpty ? [true, true, true] : s.files.menu(at: place, rows: names).map(\.enabled)))
        }

        try await s.fixture.model.settings.setFileOpener(.builtIn)
        let menu = try #require(s.actions.menu(at: place, revision: revision, rows: rows("notes.txt")))
        let external = menu.items[1]
        #expect(external.title == L("ui-files-action-open-external") && external.identifier?.rawValue == "files-menu-open-external")
        #expect(external.isEnabled)
        let rename = try #require(menu.items.first { $0.identifier?.rawValue == "files-menu-rename" })
        #expect((rename.keyEquivalent, rename.keyEquivalentModifierMask) == ("\r", []))
        _ = (rename.target as? NSObject)?.perform(rename.action, with: rename)
        try await s.fixture.waitUntil { s.model.naming != nil }
        #expect(s.model.naming?.place == place && s.model.naming?.row == "notes.txt")
        #expect(s.model.nameDraft == "notes.txt")
        s.model.cancelName()
        #expect(s.model.naming == nil)
        s.actions.rename(at: place, revision: revision, row: "notes.txt", name: "notes.txt")
        let renames = s.app.mockCalls(call: MockCall.filesRename)
        await s.model.commitName(store: s.files)?()
        #expect(s.model.naming == nil && s.model.nameError == nil)
        #expect(s.app.mockCalls(call: MockCall.filesRename) == renames)

        let before = s.queue.count
        let download = try #require(menu.items.first { $0.identifier?.rawValue == "files-menu-download" })
        #expect(download.isEnabled)
        _ = (download.target as? NSObject)?.perform(download.action, with: download)
        try await s.fixture.waitUntil { s.queue.count == before + 1 }
        #expect(s.queue.last?.direction == .download && s.queue.last?.name == "notes.txt")

        #expect(s.app.mockDisconnect(session: session))
        try await s.fixture.waitUntil { s.files.snapshot.status == .offline }
        for picked in [rows("logs"), []] {
            let menu = try #require(s.actions.menu(at: place, revision: revision, rows: picked))
            #expect(!menu.items.isEmpty)
            let on = menu.items.filter(\.isEnabled).compactMap { $0.identifier?.rawValue }
            #expect(on == (picked.isEmpty ? [] : ["files-menu-copy-path"]))
        }
    }

    @Test func toolbarActionsAndCopyFollowSelectionAndPlace() async throws {
        let board = NSPasteboard(name: s.board)
        defer { board.releaseGlobally() }
        #expect(![FileAction.copyPath, .move, .permissions].contains { s.actions.canRun($0) })
        s.files.select(ids: ["current"], at: place)
        #expect(!s.files.selectedRows.isEmpty)
        #expect(s.actions.canRun(.copyPath) && s.actions.canRun(.move) && !s.actions.canRun(.permissions))
        s.files.select(ids: ["notes.txt"], at: place)
        #expect(s.actions.canRun(.permissions))
        s.actions.beginRows(.copyPath)
        try await s.fixture.waitUntil { board.string(forType: .string) == "/home/mock/notes.txt" }
        s.actions.beginRows(.permissions)
        try await s.fixture.waitUntil { s.model.form?.rows == ["notes.txt"] }
        #expect(s.model.form?.kind == .mode(FileModes(mode: 0o644, mixed: 0)))

        let status = seededStatus()
        await s.actions.perform(.copyPath, at: place, revision: revision, rows: rows("notes.txt", "logs"))
        #expect(status.error == nil)
        #expect(board.string(forType: .string) == "/home/mock/notes.txt\n/home/mock/logs", "Copy both selected paths")
        #expect(await s.files.go(session: place.session, path: "logs").message == nil)
        await s.actions.perform(.copyPath, at: place, revision: revision, rows: rows("deploy.sh"))
        #expect(status.error == L("files-list-changed"))
        #expect(board.string(forType: .string) == "/home/mock/notes.txt\n/home/mock/logs", "A stale copy must leave the previous value intact")
    }

    @Test func moveToMovesIntoTheTypedFolderAndKeepsTheFormOnARefusal() async throws {
        await s.actions.perform(.move, at: place, revision: revision, rows: rows("deploy.sh"))
        let form = try #require(s.model.form)
        #expect(form.kind == .move && form.place == place)
        #expect(form.subject == "deploy.sh" && s.model.moveDraft == place.dir)
        s.model.moveDraft = "nowhere"
        await s.model.commitMove(store: s.files)?()
        #expect(s.model.formError == L("error-file-not-found") && s.model.form == form)
        #expect(!s.model.formBusy)
        s.model.cancelForm()
        #expect(s.model.form == nil)

        await s.actions.perform(.move, at: place, revision: revision, rows: rows("notes.txt", "deploy.sh"))
        #expect(s.model.form?.subject == labelCount(id: "ui-files-delete-count", n: 2))
        let renames = s.app.mockCalls(call: MockCall.filesRename)
        s.model.moveDraft = "logs"
        await s.model.commitMove(store: s.files)?()
        #expect(s.model.form == nil && s.model.formError == nil)
        #expect(s.app.mockCalls(call: MockCall.filesRename) == renames + 2)
        #expect(!s.listed("notes.txt", on: session) && !s.listed("deploy.sh", on: session))
    }

    @Test func aPartlyFailedMoveKeepsOnlyTheRowsLeftBehind() async throws {
        await s.actions.perform(.move, at: place, revision: revision, rows: rows("notes.txt", "deploy.sh"))
        let serial = try #require(s.model.form).serial
        s.model.moveDraft = "logs"
        s.app.mockFailNext(call: MockCall.filesRename)
        await s.model.commitMove(store: s.files)?()
        let form = try #require(s.model.form)
        #expect(form.serial == serial && form.rows == ["notes.txt"] && form.subject == "notes.txt")
        let error = try #require(s.model.formError)
        #expect(error.contains("notes.txt") && !error.contains("deploy.sh") && !error.contains("\n"))
        #expect(s.listed("notes.txt", on: session) && !s.listed("deploy.sh", on: session))
        await s.model.commitMove(store: s.files)?()
        #expect(s.model.form == nil && s.model.formError == nil && !s.listed("notes.txt", on: session))
    }

    @Test func permissionsSendOnlyTheBitsChanged() async throws {
        await s.actions.perform(.permissions, at: place, revision: revision, rows: rows("current"))
        #expect(s.window.filesStatus.error != nil && s.model.form == nil)

        await s.actions.perform(.permissions, at: place, revision: revision, rows: rows("notes.txt", "deploy.sh"))
        #expect(s.window.filesStatus.error == nil && s.model.form?.kind == .mode(FileModes(mode: 0o644, mixed: 0o111)))
        #expect(s.model.modeState(0o400) == true && s.model.modeState(0o020) == false)
        #expect([0o100, 0o010, 0o001].allSatisfy { s.model.modeState($0) == nil })
        #expect(s.model.octalText == "---")
        s.model.setModeBit(0o020, true)
        let sent = s.app.mockCalls(call: MockCall.filesSetMode)
        await s.model.commitMode(store: s.files)?()
        #expect(s.model.form == nil)
        #expect(s.app.mockCalls(call: MockCall.filesSetMode) == sent + 2)
        #expect(s.mode("notes.txt", on: session) == "-rw-rw-r--" && s.mode("deploy.sh", on: session) == "-rwxrwxr-x")

        await s.actions.perform(.permissions, at: place, revision: revision, rows: rows("notes.txt", "deploy.sh"))
        s.model.setModeBit(0o001, false)
        #expect(s.model.octalText == "--4")
        await s.model.commitMode(store: s.files)?()
        #expect(s.mode("deploy.sh", on: session) == "-rwxrwxr--" && s.mode("notes.txt", on: session) == "-rw-rw-r--")
        #expect(s.app.mockCalls(call: MockCall.filesSetMode) == sent + 3)

        await s.actions.perform(.permissions, at: place, revision: revision, rows: rows("notes.txt"))
        #expect(s.model.octalText == "664")
        s.model.editOctal("600")
        #expect(s.model.modeState(0o040) == false && s.model.octalText == "600")
        s.model.editOctal("68")
        #expect(s.model.octalText == "68" && s.model.modeState(0o040) == false)
        #expect(s.model.commitMode(store: s.files) == nil && s.model.formError == L("ui-files-mode-octal-invalid"))
        #expect(s.app.mockCalls(call: MockCall.filesSetMode) == sent + 3)
        s.model.setModeBit(0o004, true)
        #expect(s.model.octalText == "604")
        await s.model.commitMode(store: s.files)?()
        #expect(s.model.form == nil && s.mode("notes.txt", on: session) == "-rw----r--")
    }

    @Test func permissionLabelsFitOnOneLine() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await Scene()
            await s.actions.perform(.permissions, at: s.place, revision: s.files.snapshot.revision, rows: [("notes.txt", "notes.txt")])
            let form = try #require(s.model.form)
            let settings = s.fixture.model.settings
            let width = CGFloat(settings.theme.metrics.sheetWidth) / 2
            var sizes: [String: CGSize] = [:]
            for language in ["en", "zh-Hans", "ru", "ja", "ko"] {
                sizes[language] = try await s.fixture.speaking(language) {
                    let sheet = FileFormSheet(form: form).environment(settings).environment(s.window).environment(s.files)
                    return NSHostingController(rootView: sheet).sizeThatFits(in: CGSize(width: width, height: 600))
                }
            }
            let english = try #require(sizes["en"])
            #expect(english.width == width)
            #expect(sizes["zh-Hans"]?.width == width)
            for (language, size) in sizes {
                #expect(size.height <= english.height + settings.theme.spacing(1), "\(language) \(size)")
            }
        }
    }

    @Test func aMixedCheckboxShowsMixedAndTakesTheBitWhenPressed() async throws {
        await s.actions.perform(.permissions, at: place, revision: revision, rows: rows("notes.txt", "deploy.sh"))
        let form = try #require(s.model.form)
        let sheet = FileFormSheet(form: form).environment(s.fixture.model.settings).environment(s.window).environment(s.files)
        let host = TestStatusHost()
        defer { host.close() }
        host.window.setContentSize(NSSize(width: 400, height: 400))
        let hosting = NSHostingView(rootView: AnyView(sheet))
        host.present(hosting)
        let box = host.element
        try await s.fixture.waitUntil(laying: hosting) { box("files-mode-owner-execute") != nil && box("files-mode-owner-read") != nil }
        let execute = try #require(box("files-mode-owner-execute"))
        #expect(AX.value(execute) == "2")
        #expect(AX.value(try #require(box("files-mode-owner-read"))) == "1")
        #expect(AX.value(try #require(box("files-mode-group-write"))) == "0")
        #expect(AX.name(execute) == L("ui-files-mode-owner") + " " + L("ui-files-mode-execute"))
        AX.press(execute)
        try await s.fixture.waitUntil { s.model.modeState(0o100) == true }
        #expect(s.model.modeState(0o010) == nil)
    }

    @Test func folderCreationAndRenameKeepTheFormOnlyOnFailure() async throws {
        let status = seededStatus()
        s.actions.beginFolder()
        #expect(status.error == nil)
        let naming = try #require(s.model.naming)
        #expect(naming.place == place && naming.row == nil)
        #expect(s.model.nameDraft == "")
        await s.commit("site")
        #expect(s.model.naming == nil && s.model.nameError == nil && s.files.selection == ["site"])
        #expect(s.listed("site", on: session))

        s.actions.beginFolder()
        await s.commit(".cache")
        #expect(s.model.naming == nil && s.files.selection.isEmpty)

        status.finish(status.start(), error: "seeded")
        s.actions.rename(at: place, revision: revision, row: "notes.txt", name: "notes.txt")
        #expect(status.error == nil)
        #expect(s.model.naming?.row == "notes.txt" && s.model.nameDraft == "notes.txt", "Start renaming after folder creation")
        let renames = s.app.mockCalls(call: MockCall.filesRename)
        await s.commit("deploy.sh")
        #expect(s.model.nameError == L("files-name-exists") && s.model.naming?.row == "notes.txt")
        #expect(s.model.nameDraft == "deploy.sh" && !s.model.nameBusy)
        await s.commit("")
        #expect(s.model.nameError == L("files-invalid-name") && s.model.naming != nil)
        #expect(s.app.mockCalls(call: MockCall.filesRename) == renames)
        await s.commit("notes.md")
        #expect(s.app.mockCalls(call: MockCall.filesRename) == renames + 1)
        #expect(s.model.naming == nil && s.model.nameError == nil && s.files.selection == ["notes.md"])
        #expect(s.listed("notes.md", on: session) && !s.listed("notes.txt", on: session))
    }

    @Test func aNameCommittedAfterTheFocusMovedStaysOnItsSession() async throws {
        s.actions.rename(at: place, revision: revision, row: "notes.txt", name: "notes.txt")
        let b = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[1]).session
        let other = try #require(s.files.place)
        s.files.select(ids: ["notes.txt"], at: other)
        #expect(s.files.selection == ["notes.txt"])
        await s.commit("a.txt")
        #expect(s.model.naming == nil && s.model.nameError == nil && s.listed("a.txt", on: session))
        #expect(!s.listed("notes.txt", on: session) && s.listed("notes.txt", on: b))
        #expect(!s.listed("a.txt", on: b))
        #expect(s.files.session == b)
        #expect(s.files.selection == ["notes.txt"])
    }

    @Test func deleteAsksAndNamesTheItems() async throws {
        let removes = s.app.mockCalls(call: MockCall.filesRemove)
        s.confirmer.answer = false
        await s.actions.perform(.delete, at: place, revision: revision, rows: rows("notes.txt"))
        let one = try #require(s.confirmer.asked.last)
        #expect(one.title == L("ui-files-delete-confirm") && one.message.hasPrefix("notes.txt\n"))
        #expect(one.message.contains(L("ui-files-delete-note")) && one.action == L("ui-delete"))
        #expect(one.cancel == L("ui-cancel") && one.identifier == "files-delete")
        #expect(s.app.mockCalls(call: MockCall.filesRemove) == removes)
        #expect(s.listed("notes.txt", on: session))

        let three = rows("backup.tar.gz", "deploy.sh", "notes.txt")
        s.files.select(ids: three.map(\.id), at: place)
        #expect(s.files.selection == three.map(\.id))
        s.confirmer.answer = true
        await s.actions.delete(at: place, revision: revision, rows: three)
        let many = try #require(s.confirmer.asked.last)
        #expect(s.confirmer.asked.count == 2)
        #expect(many.message.hasPrefix(labelCount(id: "ui-files-delete-count", n: 3) + "\n"))
        #expect(many.message.contains(L("ui-files-delete-note")))
        #expect(s.app.mockCalls(call: MockCall.filesRemove) == removes + 3)
        #expect(s.window.filesStatus.error == nil)
        #expect(three.allSatisfy { !s.listed($0.id, on: session) })
        #expect(s.files.selection.isEmpty)
    }

    @Test(arguments: [false, true]) func staleDeleteConfirmationIsRefused(reconnect: Bool) async throws {
        let removes = s.app.mockCalls(call: MockCall.filesRemove)
        s.confirmer.hold()
        defer { s.confirmer.release() }
        let actions = s.actions
        let delete = Task {
            let picked = rows("notes.txt")
            if reconnect { await actions.perform(.delete, at: place, revision: revision, rows: picked) }
            else { await actions.delete(at: place, revision: revision, rows: picked) }
        }
        try await s.fixture.waitUntil { s.confirmer.asked.count == 1 }
        if reconnect {
            #expect(s.app.mockDisconnect(session: session))
            try await s.fixture.waitUntil { s.files.snapshot.status == .offline }
            #expect(s.app.mockReconnected(session: session))
            try await s.fixture.waitUntil {
                s.files.snapshot.status == .ready && s.files.snapshot.actionable && s.files.snapshot.visit != place.visit
                    && s.files.snapshot.path == place.dir
            }
        } else {
            #expect(await s.files.go(session: session, path: "/home/mock/logs").message == nil)
        }
        s.confirmer.release()
        await delete.value
        #expect(s.app.mockCalls(call: MockCall.filesRemove) == removes)
        #expect(s.window.filesStatus.error == L("files-list-changed"))
        if reconnect { #expect(s.listed("notes.txt", on: session)) }
    }

    private func replaceNotes() async {
        #expect(await s.files.rename(at: place, revision: revision, row: "notes.txt", name: "kept.txt").message == nil)
        #expect(await s.files.makeFolder(at: place, name: "notes.txt").message == nil)
    }

    @Test func aConfirmedDeleteSparesARowReplacedMeanwhile() async throws {
        s.confirmer.hold()
        defer { s.confirmer.release() }
        let actions = s.actions
        let delete = Task { await actions.delete(at: place, revision: revision, rows: rows("notes.txt")) }
        try await s.fixture.waitUntil { s.confirmer.asked.count == 1 }
        await replaceNotes()
        s.confirmer.release()
        await delete.value
        #expect(s.window.filesStatus.error == L("files-list-changed"))
        #expect(s.listed("notes.txt", on: session))
    }

    @Test(arguments: [FileAction.delete, .move, .permissions, .rename]) func aMenuSparesARowReplacedWhileItWasOpen(action: FileAction) async throws {
        let menu = try #require(s.actions.menu(at: place, revision: revision, rows: rows("notes.txt")))
        let item = try #require(menu.items.first { $0.identifier?.rawValue == FileActions.label(action).1 })
        await replaceNotes()
        _ = (item.target as? NSObject)?.perform(item.action, with: item)
        try await s.fixture.waitUntil { s.window.filesStatus.error != nil || s.model.form != nil || s.model.naming != nil }
        s.model.moveDraft = "logs"
        s.model.setModeBit(0o001, false)
        await s.model.commitMove(store: s.files)?()
        await s.model.commitMode(store: s.files)?()
        await s.commit("other")
        #expect([s.window.filesStatus.error, s.model.formError, s.model.nameError].compactMap(\.self) == [L("files-list-changed")])
        #expect(s.listed("notes.txt", on: session))
    }

    @Test func aRenameBarSparesARowReplacedWhileItWasOpen() async throws {
        s.actions.rename(at: place, revision: revision, row: "notes.txt", name: "notes.txt")
        await replaceNotes()
        await s.commit("other")
        #expect(s.model.nameError == L("files-list-changed") && s.model.naming != nil)
        #expect(s.listed("notes.txt", on: session))
    }

    @Test func aCancelledNameBarLeavesTheSelectionAlone() async throws {
        s.files.select(ids: ["deploy.sh"], at: place)
        s.actions.beginFolder()
        s.model.nameDraft = "late"
        #expect(s.app.mockHold(call: MockCall.filesMakeDir))
        let calls = s.app.mockCalls(call: MockCall.filesMakeDir)
        let commit = try #require(s.model.commitName(store: s.files))
        let naming = Task { await commit() }
        try await s.fixture.waitUntil { s.app.mockCalls(call: MockCall.filesMakeDir) == calls + 1 }
        s.model.cancelName()
        #expect(s.app.mockRelease(call: MockCall.filesMakeDir))
        await naming.value
        #expect(s.listed("late", on: session) && s.files.selection == ["deploy.sh"])
    }

    @Test func actionsKeepTheSessionTheyStartedOn() async throws {
        s.confirmer.hold()
        defer { s.confirmer.release() }
        let actions = s.actions
        let delete = Task { await actions.delete(at: place, revision: revision, rows: [("notes.txt", "notes.txt")]) }
        try await s.fixture.waitUntil { s.confirmer.asked.count == 1 }
        let b = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[1]).session
        #expect(s.files.session == b)
        s.confirmer.release()
        await delete.value
        #expect(s.window.filesStatus.error == nil && !s.listed("notes.txt", on: session))
        #expect(s.listed("notes.txt", on: b))
    }

    @Test(arguments: [true, false]) func uploadRequiresPickedFiles(cancel: Bool) async throws {
        let status = seededStatus()
        if !cancel {
            let picked = ["/tmp/rokan-upload/a.txt", "/tmp/rokan-upload/b.txt"]
            for path in picked { #expect(s.app.mockLocal(path: path, size: 4)) }
            s.picker.many = picked
        }
        let before = s.queue.count
        await s.actions.perform(.upload, at: place, revision: revision, rows: [])
        #expect(s.picker.askedMany == 1)
        if cancel {
            #expect(s.queue.count == before && status.error == nil)
            return
        }
        try await s.fixture.waitUntil { s.queue.count == before + 2 }
        let added = s.queue.dropFirst(before)
        #expect(added.map(\.name).sorted() == ["a.txt", "b.txt"])
        #expect(added.allSatisfy { $0.direction == .upload && $0.to == "/home/mock/" })
        #expect(s.window.filesStatus.error == nil)
    }

    @Test func anUploadPickedAfterTheListMovedIsRefused() async throws {
        #expect(s.app.mockLocal(path: "/tmp/rokan-upload/a.txt", size: 4))
        s.picker.many = ["/tmp/rokan-upload/a.txt"]
        s.picker.hold()
        defer { s.picker.release() }
        let before = s.queue.count
        s.actions.beginUpload()
        try await s.fixture.waitUntil { s.picker.askedMany == 1 }
        try await enterLogs()
        s.picker.release()
        try await s.fixture.waitUntil { s.window.filesStatus.error == L("files-list-changed") }
        #expect(s.queue.count == before)
    }

    @Test func downloadSendsTheSelectionToTheDownloadsFolder() async throws {
        s.files.select(ids: ["notes.txt", "logs"], at: place)
        #expect(Set(s.files.selection) == ["notes.txt", "logs"])
        let before = s.queue.count
        s.actions.beginDownload()
        try await s.fixture.waitUntil { s.queue.count == before + 2 }
        let added = s.queue.dropFirst(before)
        #expect(added.allSatisfy { $0.direction == .download && $0.to == s.downloads + "/" })
        #expect(s.window.filesStatus.error == nil)
    }

    @Test(arguments: [("logs", "/home/mock/logs/dropped.txt"), (nil, "/home/mock/dropped.txt")] as [(String?, String)])
    func aDropUploadsIntoTheFolderRowOrTheListedDirectory(folder: String?, remote: String) async throws {
        let path = "\(s.local)/dropped.txt"
        #expect(s.app.mockLocal(path: path, size: 4))
        let into = try folder.map { try s.fixture.fileID(s.files, named: $0) }
        await s.actions.upload(at: place, local: [path], into: into)
        let row = try #require(s.queue.first)
        #expect(s.queue.count == 1 && s.stores.transfers.remotePath(row.id) == remote)
        #expect(s.window.filesStatus.error == nil)
    }

    @Test func aRefusedDropShowsItsReason() async throws {
        let old = place
        let path = "\(s.local)/dropped.txt"
        #expect(s.app.mockLocal(path: path, size: 4))
        try await enterLogs()
        await s.actions.upload(at: old, local: [path], into: nil)
        #expect(s.window.filesStatus.error == L("files-list-changed") && s.queue.isEmpty)

        let place = try #require(s.files.place)
        await s.actions.upload(at: place, local: [path], into: nil)
        #expect(s.window.filesStatus.error == L("files-list-changed") && s.queue.count == 1)

        await s.actions.upload(at: place, local: [path, "\(s.local)/unregistered.txt"], into: nil)
        #expect(s.window.filesStatus.error?.isEmpty == false && s.window.filesStatus.error != L("files-list-changed"))
        #expect(s.queue.count == 1)
    }

    @Test(arguments: ["notes.txt", "deploy.sh", "backup.tar.gz"])
    func promiseReportsItsTransferOutcome(name: String) async throws {
        let promised = try s.promise(name, at: place)
        try await s.fixture.waitUntil { s.app.mockTransfers() == 1 }
        if name == "deploy.sh" {
            #expect(s.app.mockTransferStep(index: 0, step: .failed))
            try await s.fixture.waitUntil { promised.returned }
            try await s.fixture.waitUntil { s.row(to: promised.path)?.state == .failed }
            let reason = try #require(s.row(to: promised.path)).status
            #expect(!reason.isEmpty && promised.error?.localizedDescription == reason)
        } else {
            #expect(s.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 0)))
            try await s.fixture.waitUntil { s.row(to: promised.path)?.state == .running }
            if name == "notes.txt" {
                await #expect(throws: Fixture.TimedOut.self) { try await s.fixture.waitUntil { promised.returned } }
                #expect(s.app.mockTransferStep(index: 0, step: .done))
                try await s.fixture.waitUntil { promised.returned }
                #expect(promised.error == nil)
            } else {
                s.stores.transfers.remove(try #require(s.row(to: promised.path)).id)
                try await s.fixture.waitUntil { promised.returned }
                #expect((promised.error as? CocoaError)?.code == .userCancelled)
            }
        }
        #expect(s.window.filesStatus.error == nil)
    }

    @Test func folderLinksAndStalePromisesReportTheirOwnFailures() async throws {
        let current = try s.fixture.fileID(s.files, named: "current")
        let expected = try #require(await s.stores.transfers.download(at: place, rows: [current], to: s.local).message)
        #expect(expected != L("files-list-changed"))
        #expect(s.queue.isEmpty)
        let link = Promised(s.actions, at: place, row: current, to: "\(s.local)/link/current")
        try await s.fixture.waitUntil { link.returned }
        #expect(s.window.filesStatus.error == expected && link.error?.localizedDescription == expected, "Reject the folder link")
        #expect(s.queue.isEmpty)

        let old = place
        let notes = try s.fixture.fileID(s.files, named: "notes.txt")
        try await enterLogs()
        let refused = Promised(s.actions, at: old, row: notes, to: "\(s.local)/promised/notes.txt")
        try await s.fixture.waitUntil { refused.returned }
        #expect(refused.error?.localizedDescription == L("files-list-changed") && s.window.filesStatus.error == L("files-list-changed"))
        #expect(s.queue.isEmpty)

        let promised = try s.promise("app.log", at: try #require(s.files.place))
        try await s.fixture.waitUntil { s.app.mockTransfers() == 1 && s.row(to: promised.path) != nil }
        #expect(s.window.filesStatus.error == L("files-list-changed"))
        #expect(s.app.mockTransferStep(index: 0, step: .done))
        try await s.fixture.waitUntil { promised.returned }
        #expect(promised.error == nil && s.window.filesStatus.error == L("files-list-changed"))
    }

    @Test(arguments: [("/Applications/Some.app", "notes.txt", true), ("", "deploy.sh", true), ("", "notes.txt", false)])
    func openingDownloadedFilesReportsEditorFailures(app: String, name: String, opens: Bool) async throws {
        #expect(await s.fixture.model.settings.setEditorApp(app).message == nil)
        s.editor.answer = opens
        try await s.open(name, at: place, ending: .done)
        #expect(s.editor.opened.count == 1)
        let last = try #require(s.editor.opened.last)
        #expect(last.path.hasPrefix("/mock/edits/"))
        #expect(last.path.hasSuffix("/\(name)"))
        #expect(last.app == app)
        #expect(s.window.filesStatus.error == (opens ? nil : L("ui-files-editor-failed")))
    }

    @Test func aLateFailureOfOpenIsStillShown() async throws {
        try await s.open("notes.txt", at: place, ending: .failed) {
            await s.actions.perform(.refresh, at: place, revision: revision, rows: [])
            #expect(s.window.filesStatus.error == nil)
        }
        #expect(s.editor.opened.isEmpty && s.queue.isEmpty)
        #expect(s.window.filesStatus.error == L("error-file-permission"))

        let now = try #require(s.files.place)
        var refused: String?
        try await s.open("deploy.sh", at: now, ending: .done) {
            let before = s.queue.count
            await s.actions.perform(.download, at: now, revision: revision, rows: rows("notes.txt", "app.sock"))
            #expect(s.queue.count == before)
            refused = s.window.filesStatus.error
        }
        #expect(s.editor.opened.count == 1)
        #expect(refused?.isEmpty == false)
        #expect(s.window.filesStatus.error == refused)
    }

    @Test func aDownloadEndingAfterALockOpensNothing() async throws {
        try await s.app.setPassword(current: nil, newPassword: "pw")
        try await s.open("notes.txt", at: place, ending: .done) {
            await s.fixture.model.lockApp()
            try? await s.fixture.waitUntil { s.fixture.model.lock.locked }
        }
        #expect(s.editor.opened.isEmpty)
    }

    @Test func openingAFolderStillEnters() async throws {
        await s.actions.perform(.open, at: place, revision: revision, rows: rows("logs"))
        try await s.fixture.waitUntil { s.files.snapshot.path == "/home/mock/logs" }
        #expect(s.editor.opened.isEmpty && s.queue.isEmpty)
        #expect(s.app.mockTransfers() == 0)
        #expect(s.window.filesStatus.error == nil)
    }
}
