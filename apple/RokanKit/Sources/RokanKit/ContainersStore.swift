// The table filters all rows locally. Keep its typed arrays across selection,
// log and pull changes, replacing only blocks published for the new list revision.

import Foundation
import Observation
import RokanCore

extension ContainerSheet: Identifiable {
    public var id: Self { self }
}

extension ContainerRequest: Identifiable {}

private struct ResourceCache {
    var rows: [ContainerRow] = []
    var images: [ImageRow] = []
    var volumes: [VolumeRow] = []
    var networks: [NetworkRow] = []
    var containerIDs: [String] = []
    var resourceIDs: [String] = []
    var version: UInt64 = 0

    mutating func update(_ model: Containers, _ state: ContainersSnapshot, previous: ContainersSnapshot?) -> Bool {
        let tab = state.tab
        if previous?.tab != tab || state.resourceTable.count == 0 {
            images = []
            volumes = []
            networks = []
            resourceIDs = []
        }
        for source in tab == .containers ? [tab] : [.containers, tab] {
            let table = source == .containers ? state.containerTable : state.resourceTable
            let old = source == .containers ? previous?.containerTable : previous?.resourceTable
            let count = Int(table.count)
            let size = Int(table.blockSize)
            for (block, stamp) in table.blocks.enumerated() {
                let start = block * size
                if let old, old.blocks.indices.contains(block), old.blocks[block] == stamp { continue }
                let page = model.resourceRows(tab: source, offset: UInt32(start), limit: table.blockSize)
                guard page.version == state.rowsVersion else { return false }
                for (index, row) in page.rows.enumerated() {
                    let i = start + index
                    switch row {
                    case .container(let value): rows.put(value, at: i)
                    case .image(let value): images.put(value, at: i)
                    case .volume(let value): volumes.put(value, at: i)
                    case .network(let value): networks.put(value, at: i)
                    }
                    if source == .containers { containerIDs.put(page.ids[index], at: i) }
                    else { resourceIDs.put(page.ids[index], at: i) }
                }
            }
            switch source {
            case .containers: rows.removeLast(rows.count - count)
            case .images: images.removeLast(images.count - count)
            case .volumes: volumes.removeLast(volumes.count - count)
            case .networks: networks.removeLast(networks.count - count)
            }
            if source == .containers { containerIDs.removeLast(containerIDs.count - count) }
            else { resourceIDs.removeLast(resourceIDs.count - count) }
        }
        version = state.rowsVersion
        return true
    }
}

private extension Array {
    mutating func put(_ value: Element, at index: Int) {
        if index == count { append(value) } else { self[index] = value }
    }
}

@MainActor @Observable public final class ContainersStore: ModelStore {
    private let containers: Containers
    private var cache = ResourceCache()
    @ObservationIgnored private var pullVersion: UInt64
    @ObservationIgnored private var outputNext: UInt64
    public private(set) var snapshot: ContainersSnapshot
    public private(set) var imageUsers: [String] = []
    public private(set) var logs: LogsSnapshot
    public private(set) var pull: PullState
    public private(set) var revealed: [String: String] = [:]
    public var rows: [ContainerRow] { cache.rows }
    public var images: [ImageRow] { cache.images }
    public var volumes: [VolumeRow] { cache.volumes }
    public var networks: [NetworkRow] { cache.networks }
    public var visibleIDs: [String] { snapshot.tab == .containers ? cache.containerIDs : cache.resourceIDs }
    public var selection: String? { snapshot.rowSelection }
    public private(set) var jump = 0
    public var selected: ContainerRow? { snapshot.selectedRow }
    public var host: String? { snapshot.connection.isEmpty ? nil : snapshot.connection }
    public var console: RokanCore.ContainerConsole {
        get { snapshot.console }
        set { containers.setConsole(console: newValue); refresh() }
    }
    public var sheet: ContainerSheet? {
        get { snapshot.sheet }
        set { containers.present(sheet: newValue, image: ""); refresh() }
    }
    public var pending: ContainerRequest? {
        get { snapshot.pending }
        set { if newValue == nil, let request = snapshot.pending { answer(request, accept: false) } }
    }

    #if canImport(RokanMock)
    public var sampleRun = false
    public var sampleHosts: [String: String] = [:]
    #endif

    public func hostName(_ target: BatchTarget) -> String {
        #if canImport(RokanMock)
        if let name = sampleHosts[target.id] { return name }
        #endif
        return target.name
    }

    public init(containers: Containers, bridge: Bridge) {
        self.containers = containers
        let initial = containers.state()
        snapshot = initial
        let progress = containers.pullDelta(version: 0, after: 0)
        pullVersion = progress.version
        outputNext = progress.next
        logs = containers.logs()
        pull = progress.data
        subscribe(bridge, [.containers])
        refresh()
    }

    private func updatePull() {
        let delta = containers.pullDelta(version: pullVersion, after: outputNext)
        let data = delta.data
        pullVersion = delta.version
        outputNext = delta.next
        if delta.reset { pull = data; return }
        for (index, layer) in zip(delta.indices, data.layers) {
            pull.layers.put(layer, at: Int(index))
        }
        if delta.dropFront > 0 { pull.other.removeFirst(Int(delta.dropFront)) }
        if !data.other.isEmpty { pull.other.append(contentsOf: data.other) }
        pull.summary = data.summary
        pull.running = data.running
        pull.ended = data.ended
        pull.success = data.success
        pull.failure = data.failure
    }

    public func refresh() {
        let versions = containers.versions()
        if versions.pullVersion != pullVersion { updatePull() }
        let initial = cache.version != snapshot.rowsVersion
        guard initial || versions.revision != snapshot.revision else { return }
        let next = containers.state()
        if initial || next.rowsVersion != cache.version || next.tab != snapshot.tab {
            var updated = cache
            guard updated.update(containers, next, previous: initial ? nil : snapshot) else {
                Task { [weak self] in self?.refresh() }
                return
            }
            cache = updated
        }
        if initial || next.rowsVersion != snapshot.rowsVersion || next.rowSelection != snapshot.rowSelection {
            let image = cache.images.first { $0.rowId == next.rowSelection }
            imageUsers = image.map { containers.imageUsers(id: $0.image.id) } ?? []
        }
        if next.disclosureVersion != snapshot.disclosureVersion {
            hideEnv()
            readLogs()
        }
        snapshot = next
    }

    func clearWindow() {
        hideEnv()
        refresh()
        readLogs()
    }

    public func setVisible(_ value: Bool) {
        containers.setVisible(on: value)
        hideEnv()
        readLogs()
    }

    public func readLogs() {
        let delta = containers.logDelta(stream: logs.stream, id: logs.id, first: logs.first, next: logs.next)
        let data = delta.data
        if delta.reset { logs = data; return }
        if delta.dropFront > 0 { logs.lines.removeFirst(Int(delta.dropFront)) }
        if !data.lines.isEmpty { logs.lines.append(contentsOf: data.lines) }
        if data.first != logs.first { logs.first = data.first }
        if data.next != logs.next { logs.next = data.next }
        if data.ended != logs.ended { logs.ended = data.ended }
        if data.following != logs.following { logs.following = data.following }
    }

    public func watch(_ host: String, id: String? = nil, interactive: Bool = false) {
        containers.watchTarget(connection: host, id: id, interactive: interactive)
        refresh()
    }

    public func watchDefault() { containers.watchDefault(); refresh() }

    public func unwatch() { containers.unwatch(); clearWindow() }
    public func refreshList() { containers.refresh() }
    public func retry() { containers.retry(); refresh() }
    public func show(_ connection: String, id: String) { containers.show(connection: connection, id: id); jump += 1; refresh() }
    public func select(_ id: String) { containers.selectRow(id: id); jump += 1; refresh() }
    public func changeTab(_ tab: RokanCore.Tab) { containers.setTab(tab: tab); refresh() }
    public func present(_ sheet: ContainerSheet, image: String = "") { containers.present(sheet: sheet, image: image); refresh() }
    public func request(_ target: String, _ action: ContainerAction) { containers.requestAction(target: target, action: action); refresh() }
    public func requestSystemPrune() { containers.requestPrune(); refresh() }
    public func answer(_ request: ContainerRequest, accept: Bool, volumes: Bool = false) {
        containers.answerRequest(id: request.id, accept: accept, volumes: volumes)
        refresh()
    }

    public func setError(_ message: String?, version: UInt64) {
        containers.setError(error: message, disclosureVersion: version)
        refresh()
    }

    public func hideEnv() { revealed.removeAll() }
    public func toggleEnv(_ key: String) {
        if let selection, revealed.removeValue(forKey: key) == nil {
            revealed[key] = containers.revealEnv(id: selection, key: key)
        }
    }

    public func setLogging(_ enabled: Bool) { containers.setLogging(on: enabled); readLogs() }
    public func follow(_ value: Bool) { containers.setFollowing(following: value); readLogs() }
    public func composeIssue(_ name: String) -> String? { snapshot.composeIssues[name] }
    public func availableImages() async throws -> [String] { try await containers.availableImages() }
    public func startPull(_ image: String) { containers.pull(image: image) }
    public func cancelPull() { containers.cancelPull() }
    public func composeFile(_ project: String) async throws -> String { try await containers.composeFile(project: project) }
    public func preview(_ spec: RunSpec) throws -> String { try containers.runPreview(spec: spec) }
    public func run(_ spec: RunSpec, enter: Bool) throws -> ContainerJob { try containers.runSelected(spec: spec, enter: enter) }
    public func createVolume(name: String, driver: String) throws -> ContainerJob { try containers.createVolume(name: name, driver: driver) }
    public func createNetwork(name: String, driver: String, subnet: String) throws -> ContainerJob {
        try containers.createNetwork(name: name, driver: driver, subnet: subnet)
    }

    public func enter(_ id: String) -> ContainerJob? { try? containers.enter(id: id) }
    public func takeEnter() -> ContainerJob? { containers.takeEnter() }
    public func finishEntry(_ job: ContainerJob, sessions: SessionsStore) async -> Bool {
        guard (try? await job.finish()) != nil else { return false }
        sessions.refresh()
        return true
    }
}
