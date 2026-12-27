// File actions bind the FilesPlace, listing revision and rows at gesture time, before any task, picker or
// confirmation, and a menu binds them when it opens. Pass them unchanged so Rust can reject stale destinations and
// rows. Retained IDs awaiting location are not an actionable selection. Keep AppKit auto-enabling off so Rust's menu
// permissions stand.
//
// A lock during an edit download leaves the copy on disk but prevents opening it. Surface download and editor
// failures even over a newer status because a failed edit may have no transfer row. For drops and promises only
// enqueue refusals take a status token. A promise must wait for settlement at the exact requested path and report
// skips or removals as cancellation.
import AppKit
import RokanCore
import RokanKit

@MainActor struct FileActions: FileTableActions {
    let store: FilesStore
    let model: FilesPanelModel
    let status: PickStatus
    let confirmer: any Confirmer
    let transfers: TransfersStore
    let picker: any FilePicker
    let downloads: String
    let settings: SettingsStore
    let editor: any EditorOpener
    let documents: DocumentsStore
    let presenter: (any DocumentPresenter)?
    let app: AppModel
    let pasteboard: any RokanKit.Pasteboard

    func perform(_ action: FileAction, at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) async {
        switch action {
        case .open: if let row = rows.first { await open(at: place, row: row.id) }
        case .openBuiltIn: if let row = rows.first { openBuiltIn(at: place, row: row.id, status.start()) }
        case .openExternal: if let row = rows.first { await openExternal(at: place, row: row.id, status.start()) }
        case .rename: if let row = rows.first { rename(at: place, revision: revision, row: row.id, name: row.name) }
        case .newFolder: name(at: place, revision: revision, row: nil, draft: "")
        case .refresh: await model.run(status) { await store.refresh(session: place.session).message }
        case .delete: await delete(at: place, revision: revision, rows: rows)
        case .download: await download(at: place, rows: rows.map(\.id))
        case .upload: await upload(at: place)
        case .copyPath: await copyPaths(at: place, rows: rows.map(\.id))
        case .move:
            _ = status.start()
            model.move(at: place, revision: revision, rows: rows)
        case .permissions: await permissions(at: place, revision: revision, rows: rows)
        }
    }

    func beginRows(_ action: FileAction) {
        guard let place = store.place, !store.selectedRows.isEmpty else { return }
        let (revision, rows) = (store.snapshot.revision, store.selection.map { (id: $0, name: $0) })
        Task { await perform(action, at: place, revision: revision, rows: rows) }
    }

    func canRun(_ action: FileAction) -> Bool {
        guard let place = store.place, !store.selectedRows.isEmpty else { return false }
        return store.menu(at: place, rows: store.selection).contains { $0.action == action && $0.enabled }
    }

    private func copyPaths(at place: FilesPlace, rows: [String]) async {
        await model.run(status) {
            switch await store.copyPaths(at: place, rows: rows) {
            case .failure(let refusal): return refusal.message
            case .success(let text):
                pasteboard.copy(text)
                return nil
            }
        }
    }

    private func permissions(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) async {
        await model.run(status) {
            switch await store.modes(at: place, rows: rows.map(\.id)) {
            case .failure(let refusal): return refusal.message
            case .success(let modes):
                model.permissions(at: place, revision: revision, rows: rows, modes: modes)
                return nil
            }
        }
    }

    func beginFolder() {
        guard let place = store.place else { return }
        name(at: place, revision: store.snapshot.revision, row: nil, draft: "")
    }

    func beginUpload() {
        guard let place = store.place else { return }
        Task { await upload(at: place) }
    }

    func beginDownload() {
        guard let place = store.place, !store.selectedRows.isEmpty else { return }
        let rows = store.selection
        Task { await download(at: place, rows: rows) }
    }

    private func upload(at place: FilesPlace) async {
        await model.run(status) {
            let paths = await picker.pickMany()
            return paths.isEmpty ? nil : await transfers.upload(at: place, local: paths).message
        }
    }

    func download(at place: FilesPlace, rows: [String]) async {
        await model.run(status) { await transfers.download(at: place, rows: rows, to: downloads).message }
    }

    func upload(at place: FilesPlace, local: [String], into row: String?) async {
        if let message = await transfers.upload(at: place, local: local, into: row).message, shows(place) {
            status.finish(status.start(), error: message)
        }
    }

    func promise(at place: FilesPlace, row: String, to path: String) async -> (any Error)? {
        switch await transfers.download(at: place, row: row, toPath: path) {
        case .failure(let refusal):
            if shows(place) { status.finish(status.start(), error: refusal.message) }
            return Self.failure(refusal.message)
        case .success(let id):
            switch await transfers.end(of: id) {
            case .done: return nil
            case .failed(let reason): return Self.failure(reason)
            case .skipped, .removed: return CocoaError(.userCancelled)
            }
        }
    }

    private func shows(_ place: FilesPlace) -> Bool { store.session == place.session }

    private static func failure(_ reason: String) -> CocoaError {
        CocoaError(.fileWriteUnknown, userInfo: [NSLocalizedDescriptionKey: reason])
    }

    func open(at place: FilesPlace, row: String) async {
        let pick = status.start()
        switch await store.enter(at: place, row: row) {
        case .failure(let refusal): status.finish(pick, error: refusal.message)
        case .success(true): status.finish(pick, error: nil)
        case .success(false):
            switch settings.snapshot.fileOpener {
            case .builtIn: openBuiltIn(at: place, row: row, pick)
            case .external: await openExternal(at: place, row: row, pick)
            }
        }
    }

    private func openBuiltIn(at place: FilesPlace, row: String, _ pick: Int) {
        switch documents.open(at: place, row: row) {
        case .failure(let refusal): status.finish(pick, error: refusal.message)
        case .success(let document):
            status.finish(pick, error: nil)
            presenter?.show(document, from: DocumentSource {
                await edit(at: place, row: row)
            } download: {
                await transfers.download(at: place, rows: [row], to: downloads).message
            })
        }
    }

    private func openExternal(at place: FilesPlace, row: String, _ pick: Int) async {
        guard let problem = await edit(at: place, row: row) else { return status.finish(pick, error: nil) }
        if shows(place) { status.fail(problem) }
    }

    private func edit(at place: FilesPlace, row: String) async -> String? {
        let lock = app.lockGeneration
        switch await transfers.edit(at: place, row: row) {
        case .failure(let refusal): return refusal.message
        case .success(let path):
            guard app.lockGeneration == lock, await !editor.open(path, with: settings.snapshot.editorApp) else { return nil }
            return L("ui-files-editor-failed")
        }
    }

    func up(session: String) async {
        await model.run(status) { await store.up(session: session).message }
    }

    func rename(at place: FilesPlace, revision: UInt64, row: String, name: String) {
        self.name(at: place, revision: revision, row: row, draft: name)
    }

    private func name(at place: FilesPlace, revision: UInt64, row: String?, draft: String) {
        _ = status.start()
        model.name(at: place, revision: revision, row: row, draft: draft)
    }

    func delete(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) async {
        let subject = fileSubject(names: rows.map(\.name))
        let confirmation = Confirmation(
            title: L("ui-files-delete-confirm"), message: subject + "\n" + L("ui-files-delete-note"), action: L("ui-delete"),
            cancel: L("ui-cancel"), identifier: "files-delete"
        )
        guard await confirmer.confirm(confirmation) else { return }
        await model.run(status) { await store.delete(at: place, revision: revision, rows: rows.map(\.id)).message }
    }

    func menu(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) -> NSMenu? {
        let menu = NSMenu(title: L("ui-panel-files"))
        menu.autoenablesItems = false
        for item in store.menu(at: place, rows: rows.map(\.id)) {
            if item.action == .newFolder, !rows.isEmpty { menu.addItem(.separator()) }
            let (title, identifier) = Self.label(item.action)
            let pick = FileMenuPick(actions: self, action: item.action, place: place, revision: revision, rows: rows)
            let entry = ActionItem(title, icon: fileActionIcon(action: item.action), action: #selector(FileMenuPick.choose(_:)))
            entry.danger = fileActionDestructive(action: item.action)
            if let (key, modifiers) = Self.key(item.action) {
                (entry.keyEquivalent, entry.keyEquivalentModifierMask) = (key, modifiers)
            }
            entry.target = pick
            entry.representedObject = pick
            entry.isEnabled = item.enabled
            entry.identifier = NSUserInterfaceItemIdentifier(identifier)
            menu.addItem(entry)
        }
        return menu
    }

    static func key(_ action: FileAction) -> (String, NSEvent.ModifierFlags)? {
        switch action {
        case .open: (String(UnicodeScalar(NSDownArrowFunctionKey)!), .command)
        case .rename: ("\r", [])
        case .delete: (String(UnicodeScalar(NSBackspaceCharacter)!), .command)
        default: nil
        }
    }

    static func label(_ action: FileAction) -> (String, String) {
        switch action {
        case .open: (L("ui-files-action-open"), "files-menu-open")
        case .openBuiltIn: (L("ui-files-action-open-built-in"), "files-menu-open-built-in")
        case .openExternal: (L("ui-files-action-open-external"), "files-menu-open-external")
        case .download: (L("ui-files-download"), "files-menu-download")
        case .copyPath: (L("ui-files-copy-path"), "files-menu-copy-path")
        case .rename: (L("ui-files-action-rename"), "files-menu-rename")
        case .move: (L("ui-files-move"), "files-menu-move")
        case .permissions: (L("ui-files-permissions"), "files-menu-permissions")
        case .delete: (L("ui-delete"), "files-menu-delete")
        case .newFolder: (L("ui-files-new-folder"), "files-menu-new-folder")
        case .upload: (L("ui-files-upload"), "files-menu-upload")
        case .refresh: (L("ui-files-refresh"), "files-menu-refresh")
        }
    }
}

@MainActor final class FileMenuPick: NSObject {
    let actions: FileActions
    let action: FileAction
    let place: FilesPlace
    let revision: UInt64
    let rows: [(id: String, name: String)]

    init(actions: FileActions, action: FileAction, place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) {
        self.actions = actions
        self.action = action
        self.place = place
        self.revision = revision
        self.rows = rows
    }

    @objc func choose(_ sender: Any?) {
        let (actions, action, place, revision, rows) = (actions, action, place, revision, rows)
        Task { await actions.perform(action, at: place, revision: revision, rows: rows) }
    }
}
