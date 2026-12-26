import Observation
import RokanCore

public typealias ProcessRows = PagedRows<ProcessRow>

private extension ProcessRows {
    convenience init(_ state: ProcessesSnapshot, _ processes: any ProcessesProtocol, previous: ProcessRows? = nil) {
        self.init(version: state.version, count: state.shown, size: state.blockSize, blocks: state.blocks, previous: previous) { offset, limit in
            let page = processes.rows(offset: offset, limit: limit)
            return (page.version, page.rows)
        }
    }
}

@MainActor @Observable public final class ProcessesStore: ModelStore {
    public private(set) var snapshot: ProcessesSnapshot
    public private(set) var rows: ProcessRows
    public var selection: String? {
        get { snapshot.selection }
        set {
            processes.select(id: newValue)
            refresh()
        }
    }
    private let processes: any ProcessesProtocol
    public var held: Bool { selection != nil }

    public init(processes: any ProcessesProtocol, bridge: Bridge) {
        self.processes = processes
        let snapshot = processes.state()
        self.snapshot = snapshot
        rows = ProcessRows(snapshot, processes)
        rows.store = self
        subscribe(bridge, [.processes])
    }

    public func claim(_ owner: String, connection: String?) {
        processes.claim(owner: owner, connection: connection)
        refresh()
    }

    public func follow(_ connection: String?, by owner: String) {
        processes.follow(owner: owner, connection: connection)
        refresh()
    }

    public func release(_ owner: String) {
        processes.release(owner: owner)
        refresh()
    }

    public func owns(_ owner: String) -> Bool { processes.owns(owner: owner) }
    public func contains(_ id: String) -> Bool { processes.contains(id: id) }

    @discardableResult public func setSort(column: String, ascending: Bool) async -> Result<Void, StoreError> {
        await attempt { try await processes.setSort(column: column, ascending: ascending) }
    }

    public func setFilter(_ text: String) {
        processes.setFilter(text: text)
        refresh()
    }

    public func menu(_ id: String) -> [ProcessAction] {
        processes.menu(id: id)
    }

    public func confirmation(_ id: String, _ action: ProcessAction) -> ProcessConfirmation? {
        processes.confirmation(id: id, action: action)
    }

    public func signal(_ id: String, _ action: ProcessAction) async -> Result<ProcessSignalled, StoreError> {
        await attempt { try await processes.signal(id: id, action: action) }
    }

    public func refresh() {
        let next = processes.state()
        guard next != snapshot else { return }
        if next.version != rows.version {
            let pages = ProcessRows(next, processes, previous: rows)
            pages.store = self
            rows = pages
        }
        snapshot = next
    }
}
