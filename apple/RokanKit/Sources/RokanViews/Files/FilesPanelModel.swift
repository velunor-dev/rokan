// Window-scoped file panel state. Path drafts follow session and directory across visits. Naming and forms
// retain the original FilesPlace, listing revision and rows across focus changes and retries so Rust can refuse
// stale operations and rows that changed since. A new folder has no row and does not send the revision. Closing
// the name bar while its request runs withdraws only the selection of the new name. Ignore
// results for replaced forms. Use fileModeChange to leave untouched bits unchanged. Report all move failures
// but exclude unconfirmed outcomes from retries.
//
// A recent reveal can take over the first listing once the browser opens. Apply only the latest request for
// the same session and landing place. Invalidate outstanding reveals on lock.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

enum FilesBody: Equatable {
    case note(String)
    case loading
    case failed(String)
    case rows(note: String?)
}

@MainActor @Observable final class FilesPanelModel {
    struct Naming: Equatable {
        let serial: Int
        let place: FilesPlace
        let revision: UInt64
        let row: String?
    }

    struct Reveal: Equatable {
        let session: String
        let id: String
    }

    enum RevealStep: Equatable {
        case run(Reveal)
        case fail(Reveal, String)

        var reveal: Reveal {
            switch self {
            case .run(let reveal), .fail(let reveal, _): reveal
            }
        }
    }

    struct Form: Equatable, Identifiable {
        enum Kind: Equatable {
            case move
            case mode(FileModes)
        }

        let serial: Int
        let place: FilesPlace
        let revision: UInt64
        let rows: [String]
        let subject: String
        let kind: Kind
        var id: Int { serial }
    }

    private(set) var revealing: Reveal?
    var pathVisible = false
    var pathRequests = 0
    private(set) var pathDraft: String?
    private(set) var naming: Naming?
    private(set) var form: Form?
    var moveDraft = ""
    private var modes = FileModes(mode: 0, mixed: 0)
    private(set) var invalidOctal = false
    private(set) var octalDraft: String?
    private(set) var formError: String?
    private(set) var formBusy = false
    var nameDraft = ""
    private(set) var nameError: String?
    private(set) var nameBusy = false
    private(set) var nameFocus = 0
    private(set) var nameFocusOnAppear = false
    private(set) var filtering = false
    private(set) var filterFocusOnAppear = false
    @ObservationIgnored weak var table: NSTableView?
    @ObservationIgnored private var owner: FilesPlace?
    @ObservationIgnored private var serial = 0
    @ObservationIgnored private var revealTurn = 0
    @ObservationIgnored private var withdrawName: (@MainActor () -> Void)?

    static func body(_ snapshot: FilesSnapshot, session: String?) -> FilesBody {
        guard session != nil else { return .note(L("ui-files-no-session")) }
        switch snapshot.status {
        case .none, .loading: return .loading
        case .failed: return .failed(snapshot.error ?? "")
        case .offline: return snapshot.path.isEmpty ? .note(L("ui-files-offline")) : .rows(note: L("ui-files-offline"))
        case .ready: return .rows(note: nil)
        }
    }

    static func canGo(_ snapshot: FilesSnapshot, session: String?) -> Bool {
        session != nil && canRefresh(snapshot) && !snapshot.path.isEmpty
    }

    static func canUp(_ snapshot: FilesSnapshot) -> Bool {
        snapshot.status == .ready && snapshot.path != "/"
    }

    static func canRefresh(_ snapshot: FilesSnapshot) -> Bool {
        snapshot.status == .ready || snapshot.status == .failed
    }

    static func canDownload(_ snapshot: FilesSnapshot, rows: IndexSet) -> Bool {
        snapshot.actionable && !rows.isEmpty
    }

    func filterShown(_ snapshot: FilesSnapshot) -> Bool {
        fileFilterShown(filtering: filtering, filter: snapshot.filter)
    }

    func toggleFilter(store: FilesStore, status: PickStatus) {
        guard filterShown(store.snapshot) else {
            filtering = true
            filterFocusOnAppear = true
            return
        }
        filtering = false
        guard let session = store.session, !store.snapshot.filter.isEmpty else { return }
        _ = status.start()
        store.setFilter(session: session, text: "")
    }

    func filterAppeared() {
        filterFocusOnAppear = false
    }

    func queue(_ reveal: Reveal) {
        revealing = reveal
        revealTurn += 1
    }

    func forgetReveal() {
        revealing = nil
        revealTurn += 1
    }

    func revealStep(store: FilesStore, sessions: SessionsStore) -> RevealStep? {
        guard let revealing else { return nil }
        guard let session = sessions.snapshot.sessions.first(where: { $0.id == revealing.session }) else {
            return .fail(revealing, L("session-not-found"))
        }
        switch session.status {
        case .failed(let message): return .fail(revealing, message)
        case .disconnected(let reason): return .fail(revealing, reason)
        case .exited: return .fail(revealing, L("files-not-connected"))
        case .connecting, .reconnecting: return nil
        case .connected:
            let open: [FilesStatus] = [.loading, .ready, .failed]
            return store.session == revealing.session && open.contains(store.snapshot.status) ? .run(revealing) : nil
        }
    }

    func reveal(_ step: RevealStep, store: FilesStore, status: PickStatus) -> (@MainActor () async -> Void)? {
        guard revealing == step.reveal else { return nil }
        revealing = nil
        guard case .run(let due) = step else {
            if case .fail(_, let reason) = step { status.fail(reason) }
            return nil
        }
        revealTurn += 1
        let turn = revealTurn
        return {
            let pick = status.start()
            let result = await store.reveal(session: due.session, id: due.id)
            guard self.revealTurn == turn, store.session == due.session else { return }
            switch result {
            case .failure(let error): status.finish(pick, error: error.message)
            case .success(let landed):
                guard let landed, let place = store.place, place.session == landed.session, place.dir.utf8.elementsEqual(landed.dir.utf8),
                      place.visit == landed.visit
                else { return status.finish(pick, error: nil) }
                if let name = landed.name { store.select(ids: [name], at: place) }
                status.finish(pick, error: landed.note)
            }
        }
    }

    func leave(session: String?, sessions: SessionsStore) {
        guard let revealing, revealing.session != session,
              sessions.snapshot.sessions.contains(where: { $0.id == revealing.session })
        else { return }
        self.revealing = nil
    }

    func editPath(_ text: String, store: FilesStore) {
        if pathDraft == nil { owner = store.place }
        pathDraft = text
    }

    func commitPath(store: FilesStore, status: PickStatus) -> (@MainActor () async -> Void)? {
        sync(store: store)
        guard let draft = pathDraft, let owner, Self.canGo(store.snapshot, session: store.session) else { return nil }
        return {
            let pick = status.start()
            let error = await store.go(session: owner.session, path: draft).message
            status.finish(pick, error: error)
            if error == nil, self.pathDraft == draft, self.owner == owner { self.cancelPath() }
        }
    }

    func cancelPath() {
        pathDraft = nil
        owner = nil
    }

    func sync(store: FilesStore) {
        guard pathDraft != nil else { return }
        guard let owner, let place = store.place, owner.session == place.session, owner.dir.utf8.elementsEqual(place.dir.utf8) else {
            return cancelPath()
        }
    }

    func up(store: FilesStore, status: PickStatus) -> (@MainActor () async -> Void)? {
        guard let session = store.session else { return nil }
        return { await self.run(status) { await store.up(session: session).message } }
    }

    func refresh(store: FilesStore, status: PickStatus) -> (@MainActor () async -> Void)? {
        guard let session = store.session else { return nil }
        return { await self.run(status) { await store.refresh(session: session).message } }
    }

    @discardableResult func setFollow(_ on: Bool, store: FilesStore, status: PickStatus) -> Task<Void, Never> {
        status.run(pending: on) { try await store.setFollow(on).get() }
    }

    @discardableResult func toggleFollow(silent: Bool, store: FilesStore, status: PickStatus, confirmer: any Confirmer) -> Task<Void, Never> {
        let on = store.snapshot.follow
        guard silent, let session = store.session else { return setFollow(!on, store: store, status: status) }
        return status.run {
            let prompt = try store.followPrompt(session: session).get()
            let question = Confirmation(
                title: prompt.text.title, message: prompt.text.message, action: prompt.text.action, cancel: L("ui-cancel"),
                identifier: "files-follow-enable"
            )
            if await confirmer.confirm(question) { try await store.enableFollow(prompt.connection).get() }
        }
    }

    func setShowHidden(_ on: Bool, store: FilesStore, status: PickStatus) async {
        await run(status) { await store.setShowHidden(on).message }
    }

    func name(at place: FilesPlace, revision: UInt64, row: String?, draft: String) {
        cancelForm()
        closeName()
        serial += 1
        naming = Naming(serial: serial, place: place, revision: revision, row: row)
        nameDraft = draft
        nameFocus += 1
        nameFocusOnAppear = true
    }

    func nameAppeared() {
        nameFocusOnAppear = false
    }

    func commitName(store: FilesStore) -> (@MainActor () async -> Void)? {
        guard let naming, !nameBusy else { return nil }
        let name = nameDraft
        nameBusy = true
        nameError = nil
        withdrawName = { store.cancelNaming() }
        return {
            let result = if let row = naming.row {
                await store.rename(at: naming.place, revision: naming.revision, row: row, name: name)
            } else {
                await store.makeFolder(at: naming.place, name: name)
            }
            guard self.naming == naming else { return }
            self.withdrawName = nil
            if let error = result.message {
                self.nameBusy = false
                self.nameError = error
                return
            }
            let focused = self.nameHoldsFocus
            self.closeName()
            if focused { self.focusTable() }
        }
    }

    func cancelName() {
        let focused = nameHoldsFocus
        closeName()
        if focused { focusTable() }
    }

    func focusTable() {
        guard let table else { return }
        table.window?.makeFirstResponder(table)
    }

    private var nameHoldsFocus: Bool {
        guard let editor = table?.window?.firstResponder as? NSTextView, editor.isFieldEditor else { return false }
        return (editor.delegate as? NSTextField)?.accessibilityIdentifier() == "files-name"
    }

    private func closeName() {
        withdrawName?()
        withdrawName = nil
        naming = nil
        nameDraft = ""
        nameError = nil
        nameBusy = false
    }

    func move(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) {
        open(.move, at: place, revision: revision, rows: rows)
        moveDraft = place.dir
    }

    func permissions(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)], modes: FileModes) {
        open(.mode(modes), at: place, revision: revision, rows: rows)
        self.modes = modes
        octalDraft = nil
        invalidOctal = false
    }

    private func open(_ kind: Form.Kind, at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)]) {
        closeName()
        serial += 1
        form = Form(
            serial: serial, place: place, revision: revision, rows: rows.map(\.id), subject: fileSubject(names: rows.map(\.name)), kind: kind
        )
        formError = nil
        formBusy = false
    }

    func modeState(_ bit: UInt32) -> Bool? {
        fileModeState(modes: modes, bit: bit)
    }

    func setModeBit(_ bit: UInt32, _ on: Bool) {
        modes = fileModeBit(modes: modes, bit: bit, on: on)
        octalDraft = nil
        invalidOctal = false
        formError = nil
    }

    var octalText: String {
        octalDraft ?? fileModeOctal(modes: modes)
    }

    func editOctal(_ text: String) {
        octalDraft = text
        let edit = editFileMode(previous: modes, text: text)
        modes = edit.modes
        formError = edit.error
        invalidOctal = edit.error != nil
    }

    func commitMove(store: FilesStore) -> (@MainActor () async -> Void)? {
        guard let form, form.kind == .move, !form.rows.isEmpty, !formBusy else { return nil }
        let to = moveDraft
        return submit(form) { await store.move(at: form.place, revision: form.revision, rows: form.rows, to: to) } kept: { failures in
            guard !failures.isEmpty else { return nil }
            let report = moveReport(failures: failures)
            self.formError = report.error
            return Form(
                serial: form.serial, place: form.place, revision: form.revision, rows: report.retry,
                subject: report.subject ?? form.subject, kind: form.kind
            )
        }
    }

    func commitMode(store: FilesStore) -> (@MainActor () async -> Void)? {
        guard let form, case .mode(let listed) = form.kind, !formBusy else { return nil }
        guard !invalidOctal else { return nil }
        let change = fileModeChange(listed: listed, edited: modes)
        return submit(form) {
            await store.setMode(at: form.place, revision: form.revision, rows: form.rows, mask: change.mask, bits: change.bits)
        }
    }

    private func submit<T>(
        _ form: Form, _ work: @escaping @MainActor () async -> Result<T, StoreError>,
        kept: @escaping @MainActor (T) -> Form? = { _ in nil }
    ) -> @MainActor () async -> Void {
        formBusy = true
        formError = nil
        return {
            let result = await work()
            guard self.form == form else { return }
            self.formBusy = false
            switch result {
            case .success(let value): self.form = kept(value)
            case .failure(let error): self.formError = error.message
            }
        }
    }

    func cancelForm() {
        form = nil
        formError = nil
        formBusy = false
    }

    @discardableResult func run(_ status: PickStatus, _ action: @MainActor () async -> String?) async -> String? {
        let pick = status.start()
        let error = await action()
        status.finish(pick, error: error)
        return error
    }
}
