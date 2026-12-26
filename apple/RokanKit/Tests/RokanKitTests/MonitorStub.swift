// Shared monitor double and store fixture. Tests deliver Bridge notifications explicitly so they can
// control the order of state changes and refreshes.
import Foundation
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing

struct MonitorSnapshot {
    var enabled: Bool
    var cpuLimit: UInt32
    var memoryLimit: UInt32
    var diskLimit: UInt32
    var hosts: [HostUsage]
    var alerts: [MonitorAlert]
}

struct MonitorHistory {
    var points: [MonitorPoint]
    var cursor: UInt64
}

struct MonitorAnswers {
    var state = MonitorSnapshot(enabled: true, cpuLimit: 90, memoryLimit: 90, diskLimit: 90, hosts: [], alerts: [])
    var panels = StubPanels()
    var tier = MonitorTier.live
    var published: [HostUsage] = []
    var version: UInt64 = 0
    var infoVersion: UInt64 = 0
    var spaceVersion: UInt64 = 0
    var agentVersion: UInt64 = 0
    var usageDelta: UsageDelta?
    var dropFront: UInt32 = 0
    var reset = true
    var hosts: [HostMonitor?] = [nil]
    var histories = [MonitorHistory(points: [], cursor: 0)]
    var deltas = [MonitorDelta(points: [], cursor: 0, reset: true)]
    var saves: [@Sendable () async throws -> Void] = [{}]
    var uninstall: @Sendable () async -> UninstallPrompt? = { nil }
    var info: [InfoLine] = []
}

final class StubMonitor: ScriptedStub<MonitorAnswers>, MonitorProtocol, @unchecked Sendable {
    init() {
        super.init(MonitorAnswers())
    }

    func localId() -> String { "00000000-0000-0000-0000-000000000000" }

    func watchLocalVisible(visible: Bool) { record("watchLocal \(visible)") { _ in } }

    func claim(slot: MonitorSlot, owner: String, connection: String?) {
        script {
            $0.reset = $0.reset || connection != $0.panels.target
            $0.panels.mount(owner, connection)
        }
    }

    func follow(slot: MonitorSlot, owner: String, connection: String?) {
        script {
            $0.reset = $0.reset || connection != $0.panels.target
            $0.panels.change(owner, connection)
        }
    }

    func release(slot: MonitorSlot, owner: String) { script { $0.panels.remove(owner) } }

    func setTier(slot: MonitorSlot, tier: MonitorTier) {
        script { $0.tier = tier; $0.reset = true }
    }

    func summary() -> MonitorSummary {
        record("summary") {
            let state = $0.state
            if state.hosts != $0.published {
                $0.version += 1
                $0.published = state.hosts
            }
            return MonitorSummary(
                enabled: state.enabled, limits: MonitorLimits(cpu: state.cpuLimit, memory: state.memoryLimit, disk: state.diskLimit),
                alerts: state.alerts, usageVersion: $0.version, localUsage: nil,
                infoVersion: $0.infoVersion, agentVersion: $0.agentVersion, spaceVersion: $0.spaceVersion, language: "en", dock: $0.panels.target, pin: $0.panels.target
            )
        }
    }

    func usageSince(version: UInt64?) -> UsageDelta {
        record("usageSince") { $0.usageDelta ?? UsageDelta(version: $0.version, reset: true, changed: $0.published, removed: []) }
    }

    func detail(slot: MonitorSlot, cursor: UInt64?) -> MonitorDetail {
        record("detail " + (cursor.map(String.init) ?? "initial")) { answers in
            let reading = Self.next(&answers.hosts)
            let seq = reading?.seq ?? 0
            let delta: MonitorDelta
            if answers.reset || cursor == nil || (answers.tier != .live && cursor != seq) {
                let history = Self.next(&answers.histories)
                delta = MonitorDelta(points: history.points, cursor: history.cursor, reset: true)
                answers.reset = false
            } else if cursor == seq {
                delta = MonitorDelta(points: [], cursor: seq, reset: false)
            } else {
                delta = Self.next(&answers.deltas)
            }
            let axis = MonitorAxis(top: 100, topText: "", halfText: "")
            return MonitorDetail(connection: answers.panels.target, tier: answers.tier, host: reading, delta: delta,
                                 dropFront: answers.dropFront, network: axis, io: axis)
        }
    }

    func retryFor(slot: MonitorSlot, item: String, connection: String) { record("retry \(connection) \(item)") { _ in } }
    func availableSpace(connection: String, directory: String) -> String? { nil }

    func infoAt(connection: String) -> Int64? { 1_800_000_000 }

    func info(connection: String) -> [InfoLine] { record("info \(connection)") { $0.info } }

    func refreshInfo(connection: String) async throws { record("refreshInfo \(connection)") { _ in } }

    func agent(connection: String) -> MonitorAgent? { record("agent \(connection)") { Self.next(&$0.hosts)?.agent } }

    func axis(peak: UInt64) -> MonitorAxis {
        record("axis \(peak)") { _ in
            MonitorAxis(top: Double(peak), topText: "", halfText: "")
        }
    }

    func setEnabled(enabled: Bool) async throws { try await record("setEnabled \(enabled)") { Self.next(&$0.saves) }() }

    func setLimit(metric: MonitorMetric, percent: UInt32) async throws {
        try await record("setLimit \(metric) \(percent)") { Self.next(&$0.saves) }()
    }

    func installAgent(connection: String) async throws {
        try await record("installAgent \(connection)") { Self.next(&$0.saves) }()
    }

    func uninstallAgent(connection: String, removeOpenssh: Bool) async throws {
        try await record("uninstallAgent \(connection)\(removeOpenssh ? " openssh" : "")") { Self.next(&$0.saves) }()
    }

    func uninstallConfirmation(connection: String) async -> UninstallPrompt? {
        await record("uninstallConfirmation \(connection)") { $0.uninstall }()
    }
}

@MainActor final class MonitorRig {
    let stub = StubMonitor()
    let store: MonitorStore
    let owner = UUID().uuidString
    private let notifications = ManualBridge()

    init() {
        store = MonitorStore(monitor: stub, bridge: notifications.bridge)
        stub.forget()
    }

    func notify(_ model: ModelId = .monitor) {
        notifications.notify(model)
    }

    func seed(_ connection: String = "c", seq: UInt64, points: [MonitorPoint]) {
        stub.script {
            $0.hosts = [host(connection, seq: seq)]
            $0.histories = [MonitorHistory(points: points, cursor: seq)]
        }
        store.claim(owner, connection: connection)
    }

    func step(seq: UInt64, points: [MonitorPoint], reset: Bool = false) {
        stub.script {
            $0.hosts = [host("c", seq: seq)]
            $0.deltas = [MonitorDelta(points: points, cursor: seq, reset: reset)]
        }
        notify()
    }
}

func host(_ connection: String, seq: UInt64, cpu: UInt16? = nil) -> HostMonitor {
    let text = MonitorText(
        status: "", cpu: "", load: "", memory: "", swap: "", uptime: "", rx: "", tx: "", read: "", written: ""
    )
    return HostMonitor(
            gpus: [], containers: [],
        usage: usage(connection, cpu: cpu), seq: seq, at: seq * 1000, cores: [], memoryTotal: nil, memoryUsed: nil, swapTotal: nil, swapUsed: nil,
        load: [], uptime: nil, swap: nil, swapLevel: .normal, rx: nil, tx: nil, read: nil, written: nil, interfaces: [], virtualInterfaces: [], disks: [],
        filesystems: [], text: text, agent: nil, items: []
    )
}

func usage(
    _ connection: String, cpu: UInt16? = nil, cpuText: String = "", cpuReadingLevel: MonitorLevel = .normal, load: String = "",
    network: String = "", uptime: String = "", note: String = ""
) -> HostUsage {
    HostUsage(
        connection: connection, status: .live, cpu: cpu, memory: nil, disk: nil,
        cpuLevel: .normal, memoryLevel: .normal, diskLevel: .normal,
        cpuReadingLevel: cpuReadingLevel, memoryReadingLevel: .normal, diskReadingLevel: .normal, cpuText: cpuText, memoryText: "", diskText: "",
        loadText: load, networkText: network, uptimeText: uptime, latency: nil, latencyText: "", osText: "", osShortText: "", distroId: "", kernelText: "",
        note: note
    )
}

@MainActor func live(_ host: HostMonitor) throws -> MonitorDisplay.Live {
    let axis = MonitorAxis(top: 100, topText: "", halfText: "")
    let connection = host.usage.connection
    let state = MonitorDisplay.make(
        target: .ssh(connection: connection, name: "web"), enabled: true, followed: connection, host: host, points: [], tier: .live,
        network: axis, io: axis
    ).state
    guard case .live(let live) = state else { return try #require(nil as MonitorDisplay.Live?, "\(state)") }
    return live
}

func point(
    _ at: UInt64, rx: UInt64? = nil, tx: UInt64? = nil, read: UInt64? = nil, written: UInt64? = nil,
    rxMax: UInt64? = nil, txMax: UInt64? = nil, readMax: UInt64? = nil, writtenMax: UInt64? = nil
) -> MonitorPoint {
    MonitorPoint(
        at: at, gap: false, gpu: nil, cpu: nil, cpuMax: nil, memory: nil, memoryMax: nil, swap: nil, swapMax: nil, load: nil,
        loadMax: nil, rx: rx, rxMax: rxMax, tx: tx, txMax: txMax, read: read, readMax: readMax, written: written,
        writtenMax: writtenMax
    )
}

@MainActor func finished<Success: Sendable, Failure: Error>(
    _ task: Task<Success, Failure>, within limit: Duration = .seconds(2)
) async -> Bool {
    let done = OSAllocatedUnfairLock(initialState: false)
    Task {
        _ = await task.result
        done.withLock { $0 = true }
    }
    return await eventually(within: limit) { done.withLock { $0 } }
}
