// A nil list reads the overview order. Only materialize blocks for visible lists.
// Keep the captured place and epoch for file operations and terminal uploads. A promised
// transfer can disappear before settlement, and an edit can fail after its row disappears.
import Observation
import RokanCore

@MainActor @Observable public final class TransfersStore: SnapshotStore<TransferHeader>, ModelStore {
    private let transfers: any TransfersProtocol
    @ObservationIgnored private var caches: [TransferList?: PagedRows<TransferRow>] = [:]

    public init(transfers: any TransfersProtocol, bridge: Bridge) {
        self.transfers = transfers
        super.init(bridge, .transfers, .settings, read: transfers.header)
    }

    public var selection: String? {
        get { snapshot.selected }
        set {
            transfers.select(id: newValue)
            refresh()
        }
    }

    public func reveal(_ id: String) {
        transfers.reveal(id: id)
        refresh()
    }

    public var detail: TransferDetail? { snapshot.detail }
    public var collapsed: [TransferGroup] { snapshot.collapsed }
    public var pendingConflict: TransferConflict? { snapshot.pending }

    public func deferConflict(_ id: String) {
        transfers.deferConflict(id: id)
        refresh()
    }

    public func showConflict(for row: String) {
        transfers.showConflict(row: row)
        refresh()
    }

    public func view(_ list: TransferList) -> TransferListHeader {
        list == .page ? snapshot.page : snapshot.panel
    }

    public func row(_ id: String) -> TransferRow? {
        _ = snapshot.version
        return transfers.row(id: id)
    }

    public func pages(_ list: TransferList?) -> PagedRows<TransferRow> {
        let previous = caches[list]
        if let previous, previous.version == snapshot.version { return previous }
        let header = list.map(view) ?? snapshot.overview
        let pages = PagedRows<TransferRow>(
            version: snapshot.version, count: header.shownCount, size: snapshot.blockSize, blocks: header.blocks, previous: previous
        ) { [transfers] offset, limit in
            let page = if let list {
                transfers.rows(list: list, offset: offset, limit: limit)
            } else {
                transfers.overviewRows(offset: offset, limit: limit)
            }
            return (page.version, page.rows)
        }
        pages.store = self
        caches[list] = pages
        return pages
    }

    public func setFilter(_ filter: TransferFilter) {
        transfers.setFilter(filter: filter)
        refresh()
    }

    @discardableResult public func setSort(_ list: TransferList, column: String?, ascending: Bool) async -> Result<Void, StoreError> {
        await attempt { try await transfers.setSort(list: list, column: column, ascending: ascending) }
    }

    public func pause(_ id: String) {
        transfers.pause(id: id)
        refresh()
    }

    public func resume(_ id: String) {
        transfers.resume(id: id)
        refresh()
    }

    public func prioritize(_ id: String) {
        transfers.prioritize(id: id)
        refresh()
    }

    public func remove(_ id: String) {
        transfers.remove(id: id)
        refresh()
    }

    public func pauseAll() {
        transfers.pauseAll()
        refresh()
    }

    public func resumeAll() {
        transfers.resumeAll()
        refresh()
    }

    public func clearFinished() {
        transfers.clearFinished()
        refresh()
    }

    @discardableResult public func retry(_ id: String) -> Result<Void, StoreError> {
        attempt { try transfers.retry(id: id) }
    }

    @discardableResult public func setParallel(_ files: UInt32) async -> Result<Void, StoreError> {
        await attempt { try await transfers.setParallel(files: files) }
    }

    @discardableResult public func setRate(_ megabytes: UInt32) async -> Result<Void, StoreError> {
        await attempt { try await transfers.setRate(megabytes: megabytes) }
    }

    public func toggle(_ group: TransferGroup) {
        transfers.toggle(group: group)
        refresh()
    }

    public func expand() {
        transfers.expand()
        refresh()
    }

    @discardableResult public func setConflict(_ policy: ConflictPolicy) async -> Result<Void, StoreError> {
        await attempt { try await transfers.setConflict(policy: policy) }
    }

    @discardableResult public func upload(at place: FilesPlace, local: [String], into row: String? = nil) async -> Result<Void, StoreError> {
        await attempt {
            try await transfers.upload(session: place.session, dir: place.dir, visit: place.visit, local: local, into: row)
        }
    }

    @discardableResult public func download(at place: FilesPlace, rows: [String], to directory: String) async -> Result<Void, StoreError> {
        await attempt {
            try await transfers.download(session: place.session, dir: place.dir, visit: place.visit, rows: rows, localDir: directory)
        }
    }

    public func download(at place: FilesPlace, row: String, toPath path: String) async -> Result<String, StoreError> {
        await attempt {
            try await transfers.downloadTo(session: place.session, dir: place.dir, visit: place.visit, row: row, local: path)
        }
    }

    public func edit(at place: FilesPlace, row: String) async -> Result<String, StoreError> {
        await attempt { try await transfers.edit(session: place.session, dir: place.dir, visit: place.visit, row: row) }
    }

    public func send(session: String, epoch: UInt64, local: [String]) async -> Result<String, StoreError> {
        await attempt { try await transfers.send(session: session, epoch: epoch, local: local) }
    }

    public func end(of id: String) async -> TransferEnd {
        await transfers.settled(id: id)
    }

    @discardableResult public func resolve(_ conflict: String, _ choice: ConflictChoice, rest: Bool) -> Result<Void, StoreError> {
        attempt { try transfers.resolve(conflict: conflict, choice: choice, rest: rest) }
    }

    public func localPath(_ id: String) -> String {
        transfers.localPath(id: id)
    }

    public func remotePath(_ id: String) -> String {
        transfers.remotePath(id: id)
    }

    public func refresh() { updateSnapshot() }
}
