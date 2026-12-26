// Swift retains observable identities and applies only complete versions. Clear the old detail before
// changing connection so Observation cannot pair a new target with the previous host.
// Mock chart points are synthetic and absent from the collector's retention window and axes.
// shortcut: keep one small reading per connection ever seen, prune on reload if catalogues churn by thousands.
import Foundation
import Observation
import RokanCore

public extension MonitorTier {
    static let liveSeconds = Int(monitorLiveSeconds())
    static let liveWindow = UInt64(liveSeconds) * 1000
    var bucketWidth: UInt64? { monitorBucketWidth(tier: self) }
}

@MainActor @Observable public final class MonitorStore: ModelStore {
    public let localId: String
    public private(set) var enabled: Bool
    public private(set) var limits: MonitorLimits
    public private(set) var alerts: [MonitorAlert]
    public private(set) var usage: [String: HostUsage] = [:]
    public private(set) var localUsage: HostUsage?
    public private(set) var connection: String?
    public private(set) var host: HostMonitor?
    public var tier: MonitorTier {
        get { displayedTier }
        set {
            guard displayedTier != newValue else { return }
            monitor.setTier(slot: slot, tier: newValue)
            displayedTier = newValue
            refresh()
        }
    }
    private var displayedTier = MonitorTier.live
    public private(set) var points: [MonitorPoint] = []
    public var otherInterfaces = false
    public private(set) var network: MonitorAxis
    public private(set) var io: MonitorAxis
    public private(set) var agentVersion: UInt64 = 0
    private var infoVersion: UInt64 = 0
    private var spaceVersion: UInt64 = 0
    private var language = ""
    @ObservationIgnored private var readings: [String: HostReading] = [:]
    @ObservationIgnored private var cursor: UInt64?
    @ObservationIgnored private var usageVersion: UInt64?
    @ObservationIgnored private var localVisible = false
    private let monitor: any MonitorProtocol
    private let slot: MonitorSlot

    public init(monitor: any MonitorProtocol, bridge: Bridge, slot: MonitorSlot = .dock, initial: MonitorSummary? = nil) {
        self.monitor = monitor
        self.slot = slot
        localId = monitor.localId()
        let state = initial ?? monitor.summary()
        enabled = state.enabled
        limits = state.limits
        alerts = state.alerts
        let empty = monitor.axis(peak: 0)
        network = empty
        io = empty
        publish(state)
        subscribe(bridge, [.monitor, .settings])
    }

    public func watchLocal(visible: Bool) {
        guard localVisible != visible else { return }
        localVisible = visible
        monitor.watchLocalVisible(visible: visible)
    }

    public func info(connection: String) -> [InfoLine] {
        _ = (infoVersion, language)
        return monitor.info(connection: connection)
    }

    public func infoAt(connection: String) -> Int64? {
        _ = (infoVersion, language)
        return monitor.infoAt(connection: connection)
    }

    public func refreshInfo(connection: String) async throws {
        try await monitor.refreshInfo(connection: connection)
    }

    public func claim(_ owner: String, connection: String?) {
        monitor.claim(slot: slot, owner: owner, connection: connection)
        publish(monitor.summary())
    }

    public func follow(_ connection: String?, by owner: String) {
        monitor.follow(slot: slot, owner: owner, connection: connection)
        publish(monitor.summary())
    }

    public func release(_ owner: String) {
        monitor.release(slot: slot, owner: owner)
        publish(monitor.summary())
    }

    public func retry(_ item: String, for target: String) {
        monitor.retryFor(slot: slot, item: item, connection: target)
    }

    public func setEnabled(_ enabled: Bool) async throws {
        defer { refresh() }
        try await monitor.setEnabled(enabled: enabled)
    }

    public func setLimit(_ metric: MonitorMetric, percent: UInt32) async throws {
        defer { refresh() }
        try await monitor.setLimit(metric: metric, percent: percent)
    }

    public func installAgent(connection: String) async throws {
        try await monitor.installAgent(connection: connection)
    }

    public func uninstallAgent(connection: String, removeOpenssh: Bool) async throws {
        try await monitor.uninstallAgent(connection: connection, removeOpenssh: removeOpenssh)
    }

    public func uninstallConfirmation(connection: String) async -> UninstallPrompt? {
        await monitor.uninstallConfirmation(connection: connection)
    }

    public func reading(_ connection: String) -> HostReading {
        if let reading = readings[connection] { return reading }
        let reading = HostReading()
        readings[connection] = reading
        return reading
    }

    public func availableSpace(connection: String, directory: String) -> String? {
        _ = spaceVersion
        return monitor.availableSpace(connection: connection, directory: directory)
    }

    public func agent(session: String, in store: SessionsStore) -> MonitorAgent? {
        _ = (agentVersion, language)
        return store.sessions.keepAgent(session: session)
    }

    public func latency(session: String, connection: String, in store: SessionsStore) -> String? {
        usage[connection].flatMap { store.sessions.monitored(session: session) ? $0.latencyText : nil }
    }

    public func agent(connection: String) -> MonitorAgent? {
        _ = (agentVersion, language)
        return monitor.agent(connection: connection)
    }

    public func refresh() {
        guard slot == .dock || connection != nil else { return }
        publish(monitor.summary())
    }

    private func publish(_ state: MonitorSummary) {
        if enabled != state.enabled { enabled = state.enabled }
        if limits != state.limits { limits = state.limits }
        if alerts != state.alerts { alerts = state.alerts }
        if agentVersion != state.agentVersion { agentVersion = state.agentVersion }
        if infoVersion != state.infoVersion { infoVersion = state.infoVersion }
        if spaceVersion != state.spaceVersion { spaceVersion = state.spaceVersion }
        if language != state.language { language = state.language }
        if localUsage != state.localUsage { localUsage = state.localUsage }
        if slot == .dock && usageVersion != state.usageVersion { refreshUsage() }
        let target = slot == .dock ? state.dock : state.pin
        guard state.enabled, target != nil else {
            clear()
            if connection != target { connection = target }
            return
        }
        let detail = monitor.detail(slot: slot, cursor: cursor)
        if connection != detail.connection {
            clear()
            connection = detail.connection
        }
        if displayedTier != detail.tier { displayedTier = detail.tier }
        if host != detail.host { host = detail.host }
        cursor = detail.delta.cursor
        if detail.delta.reset {
            if points != detail.delta.points { points = detail.delta.points }
        } else if !detail.delta.points.isEmpty || detail.dropFront > 0 {
            points.removeFirst(Int(detail.dropFront))
            points.append(contentsOf: detail.delta.points)
        }
        #if canImport(RokanMock)
        if detail.delta.reset { seeded = false }
        if seeded {
            guard !detail.delta.points.isEmpty || detail.dropFront > 0 else { return }
            if points.count > MonitorTier.liveSeconds { points.removeFirst(points.count - MonitorTier.liveSeconds) }
            seedAxes()
            return
        }
        #endif
        if network != detail.network { network = detail.network }
        if io != detail.io { io = detail.io }
    }

    private func clear() {
        cursor = nil
        if host != nil { host = nil }
        if !points.isEmpty {
            points = []
            network = monitor.axis(peak: 0)
            io = network
        }
    }

    private func refreshUsage() {
        let delta = monitor.usageSince(version: usageVersion)
        if delta.reset {
            let rows = Dictionary(uniqueKeysWithValues: delta.changed.map { ($0.connection, $0) })
            for id in usage.keys where rows[id] == nil { reading(id).usage = nil }
            for (id, row) in rows where usage[id] != row { reading(id).usage = row }
            if usage != rows { usage = rows }
        } else {
            for id in delta.removed { update(id, nil) }
            for row in delta.changed { update(row.connection, row) }
        }
        usageVersion = delta.version
    }

    private func update(_ id: String, _ row: HostUsage?) {
        guard usage[id] != row else { return }
        reading(id).usage = row
        usage[id] = row
    }

    #if canImport(RokanMock)
    public func seedChartHistory() {
        let count = MonitorTier.liveSeconds - 1
        guard let last = points.last, last.at >= UInt64(count) * 1000 else { return }
        points = (0..<count).map { index in
            let phase = Double(index)
            func wave(_ offset: Double, _ scale: Double, _ current: UInt64?, seconds: Double = 24) -> UInt64 {
                let weight = (1 - cos(.pi * min(1, (Double(count) - phase) / seconds))) / 2
                let value = (380 + 180 * sin(phase / 17 + offset) + 90 * sin(phase / 6 + offset)) * scale
                guard let current else { return UInt64(value) }
                return UInt64((value * weight + Double(current) * (1 - weight)).rounded())
            }
            func traffic(_ offset: Double, _ scale: Double, _ current: UInt64?) -> UInt64 {
                let peak = Double(current ?? 0)
                guard peak > 650 * scale else { return wave(offset, scale, current) }
                return wave(offset, peak / 650, current, seconds: 48)
            }
            var sample = last
            sample.at -= UInt64(count - index) * 1000
            sample.gap = false
            sample.cpu = UInt16(wave(0, 1, last.cpu.map(UInt64.init)))
            sample.gpu = last.gpu.map { UInt16(wave(5, 1, UInt64($0))) }
            sample.rx = traffic(1, 320, last.rx)
            sample.tx = traffic(2, 128, last.tx)
            sample.read = wave(3, 2048, last.read)
            sample.written = wave(4, 4096, last.written)
            return sample
        } + [last]
        seeded = true
        seedAxes()
    }

    @ObservationIgnored private var seeded = false

    private func seedAxes() {
        network = monitor.axis(peak: points.reduce(0) { max($0, $1.rx ?? 0, $1.tx ?? 0) })
        io = monitor.axis(peak: points.reduce(0) { max($0, $1.read ?? 0, $1.written ?? 0) })
    }
    #endif
}

@MainActor @Observable public final class HostReading {
    public fileprivate(set) var usage: HostUsage?
}
