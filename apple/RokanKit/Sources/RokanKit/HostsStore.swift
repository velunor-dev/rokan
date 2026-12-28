// Host catalogue, sidebar members and overview selection. Reject blocks from a different revision and refresh
// instead of resolving old indexes against new rows. Invalidate both caches on language changes too because Rust
// localizes rows without changing the revision. Lightweight group blocks are uncapped until invalidation.
// showTerminal shows the session of a host as it is, also one that failed or is not connected yet.
import Observation
import RokanCore

public enum HostTableItem: Equatable, Sendable {
    case section(Section)
    case host(index: Int)
}

public enum OpenResult: Equatable, Sendable {
    case connected(tab: String)
    case editing
    case failed(String)
}

@MainActor @Observable public final class HostsStore: ModelStore {
    public let hosts: any HostsProtocol
    public private(set) var snapshot: HostsSnapshot
    public var selected: HostRow? {
        get { snapshot.selected }
        set {
            guard newValue?.id != snapshot.selected?.id else { return }
            hosts.selectHost(id: newValue?.id)
            refresh()
        }
    }
    @ObservationIgnored public private(set) var rowsCalls = 0
    @ObservationIgnored private(set) var blocks: [Int: [HostRow]] = [:]
    @ObservationIgnored private var recent: [Int] = []
    @ObservationIgnored public private(set) var groupHostsCalls = 0
    @ObservationIgnored private var groupBlocks: [String?: [Int: [GroupHost]]] = [:]
    @ObservationIgnored private var ids: [String]?
    @ObservationIgnored private var desktopRows: [HostRow]?
    @ObservationIgnored private var language = currentLanguage()
    private let sessions: SessionsStore
    private let model: AppModel
    private static let blockSize = 200
    private static let maxBlocks = 8

    public init(hosts: any HostsProtocol, sessions: SessionsStore, bridge: Bridge, app: AppModel) {
        self.hosts = hosts
        self.sessions = sessions
        model = app
        snapshot = hosts.state()
        subscribe(bridge, [.hosts, .settings])
    }

    public var displayCount: Int { Int(snapshot.displayCount) }

    public func item(at display: Int) -> HostTableItem {
        let sections = snapshot.sections
        var (low, high) = (0, sections.count)
        while low < high {
            let middle = (low + high) / 2
            if Int(sections[middle].header) <= display { low = middle + 1 } else { high = middle }
        }
        guard low > 0 else { return .host(index: display) }
        let section = sections[low - 1]
        let header = Int(section.header)
        return display == header ? .section(section) : .host(index: Int(section.start) + display - header - 1)
    }

    public func toggle(section group: String?) {
        hosts.toggleSection(group: group)
        refresh()
    }

    public func row(at index: Int) -> HostRow? {
        guard index >= 0, index < Int(snapshot.shown) else { return nil }
        let number = index / Self.blockSize
        if let block = blocks[number] {
            recent.removeAll { $0 == number }
            recent.append(number)
            return block.indices.contains(index % Self.blockSize) ? block[index % Self.blockSize] : nil
        }
        rowsCalls += 1
        let revision = snapshot.revision
        let page = hosts.rows(offset: UInt32(number * Self.blockSize), limit: UInt32(Self.blockSize))
        guard page.revision == revision else {
            refresh()
            return nil
        }
        blocks[number] = page.rows
        recent.append(number)
        if recent.count > Self.maxBlocks { blocks[recent.removeFirst()] = nil }
        return page.rows.indices.contains(index % Self.blockSize) ? page.rows[index % Self.blockSize] : nil
    }

    public func host(_ id: String) -> HostRow? {
        _ = snapshot.revision
        return hosts.row(id: id)
    }

    public func shown() -> [String] {
        let limit = snapshot.shown
        if let ids { return ids }
        let ids = hosts.rows(offset: 0, limit: limit).rows.map(\.id)
        self.ids = ids
        return ids
    }

    public func desktops() -> [HostRow] {
        guard snapshot.desktops > 0 else { return [] }
        if let desktopRows { return desktopRows }
        let rows = hosts.desktopRows()
        desktopRows = rows
        return rows
    }

    public func toggleDesktops() {
        hosts.toggleDesktops()
        refresh()
    }

    public func setBatch(window: String, on: Bool) {
        hosts.setBatch(window: window, on: on)
        refresh()
    }

    @discardableResult public func reload() async -> Result<Void, StoreError> {
        await attempt { try await hosts.reload() }
    }

    public func setQuery(_ query: String) {
        hosts.setQuery(query: query)
        refresh()
    }

    public func setScope(_ scope: Scope) {
        hosts.setScope(scope: scope)
        refresh()
    }

    public func setStatusFilter(_ filter: HostStatusFilter) {
        hosts.setStatusFilter(filter: filter)
        refresh()
    }

    @discardableResult public func setSort(column: String, ascending: Bool) async -> Result<Void, StoreError> {
        await attempt { try await hosts.setSort(column: column, ascending: ascending) }
    }

    @discardableResult public func setGrouped(_ grouped: Bool) async -> Result<Void, StoreError> {
        await attempt { try await hosts.setGrouped(grouped: grouped) }
    }

    @discardableResult public func setFavorite(ids: [String], favorite: Bool) async -> Result<Void, StoreError> {
        await attempt { try await hosts.setFavorite(ids: ids, favorite: favorite) }
    }

    @discardableResult public func moveToGroup(ids: [String], group: String?, approval: MoveApproval? = nil) async -> Result<Void, StoreError> {
        await attempt { try await hosts.moveToGroup(ids: ids, group: group, approval: approval) }
    }

    public func delete(ids: [String], using flow: RevokeFlow) async -> RevokeStep {
        defer { refresh() }
        return await flow.delete(.hosts(ids: ids))
    }

    @discardableResult public func delete(ids: [String], keep: [String]) async -> Result<Void, StoreError> {
        await attempt { try await hosts.delete(ids: ids, keep: keep) }
    }

    @discardableResult public func setTags(id: String, tags: [String]) async -> Result<Void, StoreError> {
        await attempt { try await hosts.setTags(id: id, tags: tags) }
    }

    @discardableResult public func createGroup(parent: String?, name: String) async -> Result<String, StoreError> {
        await attempt { try await hosts.createGroup(parent: parent, name: name) }
    }

    @discardableResult public func renameGroup(id: String, name: String) async -> Result<Void, StoreError> {
        await attempt { try await hosts.renameGroup(id: id, name: name) }
    }

    @discardableResult public func deleteGroup(id: String) async -> Result<Void, StoreError> {
        await attempt { try await hosts.deleteGroup(id: id) }
    }

    public func menu(ids: [String]) -> [MenuItem] {
        hosts.menu(ids: ids)
    }

    public func commandTargets() -> [BatchTarget] {
        _ = snapshot.revision
        return hosts.commandTargets()
    }

    public func address(id: String) -> String {
        hosts.address(id: id)
    }

    public func globalSearch(_ query: String, current: String?) -> [SearchResult] {
        model.app.globalSearch(query: query, current: current)
    }

    public func groupHost(_ group: String?, at index: Int) -> GroupHost? {
        let number = index / Self.blockSize
        if let block = groupBlocks[group]?[number] {
            return block.indices.contains(index % Self.blockSize) ? block[index % Self.blockSize] : nil
        }
        groupHostsCalls += 1
        let revision = snapshot.revision
        let page = hosts.groupHosts(group: group, offset: UInt32(number * Self.blockSize), limit: UInt32(Self.blockSize))
        guard page.revision == revision else {
            refresh()
            return nil
        }
        groupBlocks[group, default: [:]][number] = page.hosts
        return page.hosts.indices.contains(index % Self.blockSize) ? page.hosts[index % Self.blockSize] : nil
    }

    private func refreshNavigation() {
        if sessions.error != nil { sessions.error = nil }
        sessions.refresh()
        model.refresh()
    }

    public func open(id: String, editor: EditorStore) async -> OpenResult {
        do {
            switch try await model.app.openHost(id: id) {
            case .connected(let tab):
                refreshNavigation()
                return .connected(tab: tab)
            case .editing:
                editor.refresh()
                return .editing
            }
        } catch {
            editor.refresh()
            return .failed(error.message)
        }
    }

    public func focus(id: String) -> Bool {
        guard model.app.focusHost(id: id) else { return false }
        refreshNavigation()
        return true
    }

    public func showTerminal(id: String) -> Bool {
        guard model.app.showTerminal(id: id) else { return false }
        refreshNavigation()
        return true
    }

    public func stopReconnecting(session: String) {
        sessions.run { sessions.sessions.stopReconnecting(session: session) }
    }

    public func cancelConnection(session: String) {
        sessions.run { sessions.sessions.cancelConnection(session: session) }
    }

    public func retry(session: String) -> String? {
        sessions.reconnect(session: session)
    }

    public func focus(session: String) {
        model.app.reviewHostKey(session: session)
        refreshNavigation()
    }

    @discardableResult public func connectInBackground(id: String) async -> Result<Void, StoreError> {
        await attempt { try await model.app.background().ask(connection: id) }
    }

    public func retryInBackground(id: String) {
        model.app.background().retry(connection: id)
        refresh()
    }

    public func disconnect(id: String) {
        sessions.run { model.app.disconnectHost(id: id) }
    }

    func refresh() {
        let snapshot = hosts.state()
        let language = currentLanguage()
        if snapshot.revision != self.snapshot.revision || language != self.language {
            self.language = language
            blocks = [:]
            ids = nil
            desktopRows = nil
            recent = []
            groupBlocks = [:]
        }
        if snapshot != self.snapshot { self.snapshot = snapshot }
    }
}
