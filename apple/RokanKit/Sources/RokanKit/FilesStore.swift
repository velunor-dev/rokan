// Sessions can move focus without a files notice. Rust locates the selection with the listing.
// Never return a row for an index captured before a relist. Two stale pages invalidate the
// actionable indexes until the next atomic read, even if the revision then stays unchanged.
// Swift strings compare canonically. Remote paths and selected names are byte identities.
import Foundation
import Observation
import RokanCore

@MainActor @Observable public final class FilesStore: ModelStore {
    public let files: any FilesProtocol
    public private(set) var session: String?
    public private(set) var snapshot: FilesSnapshot
    public private(set) var selection: [String] = []
    public private(set) var selectedRows = IndexSet()
    @ObservationIgnored public private(set) var rowsCalls = 0
    @ObservationIgnored private var blocks: [Int: [FileRow]] = [:]
    @ObservationIgnored private var recent: [Int] = []
    @ObservationIgnored private var selectionVersion: UInt64?
    @ObservationIgnored private var language = currentLanguage()
    public private(set) var place: FilesPlace?
    private static let blockSize = 200
    private static let maxBlocks = 8

    public init(files: any FilesProtocol, bridge: Bridge) {
        self.files = files
        let state = files.focusedState(knownSelection: nil)
        snapshot = state.snapshot
        publish(state)
        subscribe(bridge, [.files, .sessions, .settings])
    }

    public func row(at index: Int) -> FileRow? {
        guard index >= 0, index < Int(snapshot.shown) else { return nil }
        let number = index / Self.blockSize
        if let block = blocks[number] {
            if recent.last != number {
                recent.removeAll { $0 == number }
                recent.append(number)
            }
            return block.indices.contains(index % Self.blockSize) ? block[index % Self.blockSize] : nil
        }
        guard let session else { return nil }
        for attempt in 0...1 {
            rowsCalls += 1
            let page = files.rows(session: session, offset: UInt32(number * Self.blockSize), limit: UInt32(Self.blockSize))
            if page.revision == snapshot.revision {
                blocks[number] = page.rows
                recent.append(number)
                if recent.count > Self.maxBlocks { blocks[recent.removeFirst()] = nil }
                let offset = index % Self.blockSize
                return attempt == 0 && page.rows.indices.contains(offset) ? page.rows[offset] : nil
            }
            if attempt == 1 {
                selectionVersion = nil
                selectedRows = []
                return nil
            }
            refresh()
            guard session == self.session, index < Int(snapshot.shown) else { return nil }
        }
        return nil
    }

    public func select(rows: IndexSet) {
        guard let place else { return }
        publish(files.selectRows(place: place, revision: snapshot.revision, indexes: rows.map { UInt32(clamping: $0) }))
    }

    public func select(ids: [String], at place: FilesPlace) {
        publish(files.selectIds(place: place, ids: ids))
    }

    public func point(row: Int) {
        guard let place else { return }
        files.point(place: place, row: self.row(at: row)?.id)
    }

    public func menu(at place: FilesPlace, rows: [String]) -> [FileMenuItem] {
        files.menu(session: place.session, dir: place.dir, visit: place.visit, rows: rows)
    }

    @discardableResult public func open(session: String) async -> Result<Void, StoreError> {
        await attempt { try await files.open(session: session) }
    }

    @discardableResult public func go(session: String, path: String) async -> Result<Void, StoreError> {
        await attempt { try await files.go(session: session, path: path) }
    }

    @discardableResult public func up(session: String) async -> Result<Void, StoreError> {
        await attempt { try await files.up(session: session) }
    }

    @discardableResult public func refresh(session: String) async -> Result<Void, StoreError> {
        await attempt { try await files.refresh(session: session) }
    }

    @discardableResult public func enter(at place: FilesPlace, row: String) async -> Result<Bool, StoreError> {
        await attempt { try await files.enter(session: place.session, dir: place.dir, visit: place.visit, row: row) }
    }

    @discardableResult public func makeFolder(at place: FilesPlace, name: String) async -> Result<Void, StoreError> {
        await attempt { try await files.makeFolder(session: place.session, dir: place.dir, visit: place.visit, name: name) }
    }

    @discardableResult public func rename(at place: FilesPlace, revision: UInt64, row: String, name: String) async -> Result<Void, StoreError> {
        await attempt {
            try await files.rename(session: place.session, dir: place.dir, visit: place.visit, revision: revision, row: row, name: name)
        }
    }

    public func cancelNaming() {
        files.cancelNaming()
    }

    @discardableResult public func delete(at place: FilesPlace, revision: UInt64, rows: [String]) async -> Result<Void, StoreError> {
        await attempt {
            try await files.delete(session: place.session, dir: place.dir, visit: place.visit, revision: revision, rows: rows)
        }
    }

    public func move(at place: FilesPlace, revision: UInt64, rows: [String], to: String) async -> Result<[FileMoveFailure], StoreError> {
        await attempt {
            try await files.moveEntries(session: place.session, dir: place.dir, visit: place.visit, revision: revision, rows: rows, to: to)
        }
    }

    @discardableResult public func setMode(
        at place: FilesPlace, revision: UInt64, rows: [String], mask: UInt32, bits: UInt32
    ) async -> Result<Void, StoreError> {
        await attempt {
            try await files.setMode(place: place, revision: revision, rows: rows, mask: mask, bits: bits)
        }
    }

    public func copyPaths(at place: FilesPlace, rows: [String]) async -> Result<String, StoreError> {
        attempt { try files.copyPaths(session: place.session, dir: place.dir, visit: place.visit, rows: rows) }
    }

    public func modes(at place: FilesPlace, rows: [String]) async -> Result<FileModes, StoreError> {
        attempt { try files.modes(session: place.session, dir: place.dir, visit: place.visit, rows: rows) }
    }

    public func search(_ query: String) -> [SearchResult] {
        files.search(query: query)
    }

    public func recentConnection(_ id: String) async -> Result<String, StoreError> {
        attempt { try files.recentConnection(id: id) }
    }

    public func reveal(session: String, id: String) async -> Result<FileReveal?, StoreError> {
        await attempt { try await files.reveal(session: session, id: id) }
    }

    @discardableResult public func setFollow(_ on: Bool) async -> Result<Void, StoreError> {
        await attempt { try await files.setFollow(on: on) }
    }

    public func followPrompt(session: String) -> Result<FollowPrompt, StoreError> {
        attempt { try files.followPrompt(session: session) }
    }

    public func enableFollow(_ connection: String) async -> Result<Void, StoreError> {
        await attempt { try await files.enableFollow(connection: connection) }
    }

    @discardableResult public func setShowHidden(_ on: Bool) async -> Result<Void, StoreError> {
        await attempt { try await files.setShowHidden(on: on) }
    }

    @discardableResult public func setSort(column: String, ascending: Bool) async -> Result<Void, StoreError> {
        await attempt { try await files.setSort(column: column, ascending: ascending) }
    }

    public func setFilter(session: String, text: String) {
        files.setFilter(session: session, text: text)
        refresh()
    }

    func refresh() {
        publish(files.focusedState(knownSelection: selectionVersion))
    }

    private func publish(_ state: FileBrowser) {
        let language = currentLanguage()
        let moved = session != state.session || !snapshot.path.utf8.elementsEqual(state.snapshot.path.utf8)
        if moved || snapshot.revision != state.snapshot.revision || language != self.language {
            self.language = language
            blocks = [:]
            recent = []
        }
        if session != state.session { session = state.session }
        if moved || snapshot != state.snapshot { snapshot = state.snapshot }
        if moved || place != state.place { place = state.place }
        guard selectionVersion != state.selectionVersion else { return }
        selectionVersion = state.selectionVersion
        if !selection.elementsEqual(state.selection, by: { $0.utf8.elementsEqual($1.utf8) }) { selection = state.selection }
        if !selectedRows.elementsEqual(state.indexes, by: { $0 == Int($1) }) { selectedRows = IndexSet(state.indexes.map(Int.init)) }
    }
}
