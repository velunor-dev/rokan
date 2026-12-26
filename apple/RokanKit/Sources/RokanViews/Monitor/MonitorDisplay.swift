// Monitor presentation for the current terminal. Require agreement between the terminal connection, followed
// connection and host before using any readings or history. Rust supplies localized values and levels. Convert
// permille to fractions for bars and percentages for CPU charts. Keep both rate series on one scale and
// distinguish aggregate peaks from averages.
import RokanCore
import RokanKit

struct MonitorDisplay: Equatable {
    enum State: Equatable {
        case none
        case off
        case localOff
        case waiting
        case status(String)
        case needsAgent(String, String)
        case failure(MonitorItem, String)
        case live(Live)
    }

    struct Value: Equatable {
        let text: String
        let level: MonitorLevel
        let fraction: Double?
        var alarm = MonitorLevel.normal
    }

    struct Rate: Equatable {
        let name: String
        let first: String
        let second: String
    }

    struct Disk: Equatable {
        let path: String
        let used: String
        let available: String
        let usage: String
        let share: String
        let fraction: Double?
        let level: MonitorLevel
    }

    typealias AgentAction = MonitorAction

    struct Agent: Equatable {
        let connection: String
        let text: String
        var detail: String?
        let note: String?
        var actions: [AgentAction]
        let busy: Bool
        var failed = false
    }

    struct Live: Equatable {
        let connection: String
        let items: [MonitorItem]

        func item(for widget: String) -> MonitorItem? {
            items.first { $0.id == (widget == "swap" ? "memory" : widget) }
        }

        let note: String
        let cpu: Value
        let load: String
        let cores: [MonitorCore]
        let memory: Value
        let memoryPercent: String
        let minuteLoad: String?
        let swap: Value?
        let rx: String
        let tx: String
        let interface: String?
        let others: [Rate]
        let read: String
        let written: String
        let disks: [Rate]
        let filesystems: [Disk]
        let gpus: [HostGpu]
        let gpuMeta: String
        let gpuChart: Chart?
        let cpuChart: Chart
        let networkChart: Chart
        let ioChart: Chart
        let networkAxis: [String]
        let ioAxis: [String]
        let agent: Agent?
    }

    static let dash = "\u{2014}"

    let state: State
    var recovery: Agent?

    static func make(
        target: SessionTarget?, localId: String? = nil, enabled: Bool, localEnabled: Bool = true, followed: String?, host: HostMonitor?, points: [MonitorPoint],
        tier: MonitorTier, network: MonitorAxis, io: MonitorAxis
    ) -> MonitorDisplay {
        let id = connection(of: target, localId: localId)
        let failure = host?.items.first { $0.id == "host" }
        let matched = followed == id && host?.usage.connection == id
        let unsupported = host?.agent?.state == .unsupported
        let panel = panelState(
            target: id != nil, enabled: enabled, localEnabled: target != .local || localEnabled,
            matched: matched, status: host?.usage.status, failed: failure != nil, unsupported: unsupported
        )
        switch panel {
        case .empty: return MonitorDisplay(state: .none)
        case .off: return MonitorDisplay(state: .off)
        case .localOff: return MonitorDisplay(state: .localOff)
        default: break
        }
        guard matched, let connection = id, let host else { return MonitorDisplay(state: .waiting) }
        let text = host.text
        let controls = host.agent.flatMap { value in
            showAgent(panel: panel, state: value.state, failed: value.failed) ? agent(connection, value) : nil
        }
        let suffix = unsupported ? "\n\(host.agent?.text ?? "")" : ""
        switch panel {
        case .needsAgent: return MonitorDisplay(state: .needsAgent(text.status, connection))
        case .failure:
            guard var failure else { return MonitorDisplay(state: .waiting) }
            failure.reason += suffix
            return MonitorDisplay(state: .failure(failure, connection), recovery: controls)
        case .status: return MonitorDisplay(state: .status(text.status + suffix), recovery: controls)
        case .live: break
        default: return MonitorDisplay(state: .waiting, recovery: controls)
        }
        let times = points.map(\.at)
        let gaps = points.map(\.gap)
        func chart(top: Double, above: [Chart.Series], below: [Chart.Series]) -> Chart {
            Chart(
                times: times, gaps: gaps, end: host.at, window: window(tier), top: top,
                above: above, below: below, bucketWidth: tier.bucketWidth
            )
        }
        func lines<T: BinaryInteger>(
            _ color: ThemeColorName, _ average: (MonitorPoint) -> T?, _ peak: (MonitorPoint) -> T?,
            scale: Double = 1
        ) -> [Chart.Series] {
            func values(_ read: (MonitorPoint) -> T?) -> [Double?] {
                points.map { read($0).map { Double($0) / scale } }
            }
            let line = Chart.Series(values: values(average), color: color, dashed: false)
            guard tier != .live else { return [line] }
            return [line, Chart.Series(values: values(peak), color: .textTertiary, dashed: true)]
        }
        return MonitorDisplay(
            state: .live(
                Live(
                    connection: connection, items: host.items, note: text.status,
                    cpu: value(text.cpu, host.usage.cpuReadingLevel, host.usage.cpu, alarm: host.usage.cpuLevel),
                    load: shown(text.load),
                    cores: host.cores,
                    memory: value(text.memory, host.usage.memoryReadingLevel, host.usage.memory, alarm: host.usage.memoryLevel),
                    memoryPercent: shown(host.usage.memoryText), minuteLoad: host.usage.loadText.isEmpty ? nil : host.usage.loadText,
                    swap: text.swap.isEmpty ? nil : value(text.swap, host.swapLevel, host.swap),
                    rx: shown(text.rx),
                    tx: shown(text.tx),
                    interface: host.interfaces.first?.name,
                    others: (host.interfaces.dropFirst() + host.virtualInterfaces).map(rate),
                    read: shown(text.read),
                    written: shown(text.written),
                    disks: host.disks.count > 1 ? host.disks.map(rate) : [],
                    filesystems: host.filesystems.map {
                        Disk(
                            path: $0.displayName, used: $0.usedText, available: $0.availableText,
                            usage: shown($0.percentText), share: shown($0.shareText),
                            fraction: $0.permille.map { Double($0) / 1000 }, level: $0.level
                        )
                    },
                    gpus: host.gpus, gpuMeta: host.gpuMeta,
                    gpuChart: host.gpus.isEmpty ? nil : chart(
                        top: 100, above: [Chart.Series(values: points.map { $0.gpu.map { Double($0) / 10 } }, color: .chartBlue, dashed: false)],
                        below: []
                    ),
                    cpuChart: chart(
                        top: 100, above: lines(.chartBlue, \.cpu, \.cpuMax, scale: 10), below: []
                    ),
                    networkChart: chart(
                        top: network.top,
                        above: lines(.chartBlue, \.rx, \.rxMax) + lines(.chartTeal, \.tx, \.txMax), below: []
                    ),
                    ioChart: chart(
                        top: io.top,
                        above: lines(.chartBlue, \.read, \.readMax) + lines(.chartTeal, \.written, \.writtenMax), below: []
                    ),
                    networkAxis: axis(network),
                    ioAxis: axis(io),
                    agent: controls
                )
            )
        )
    }

    static func connection(of target: SessionTarget?, localId: String? = nil) -> String? {
        switch target {
        case .ssh(let connection, _): connection
        case .local: localId
        case nil: nil
        }
    }

    static func color(_ level: MonitorLevel) -> ThemeColorName {
        switch level {
        case .normal: .text
        case .high: .statusWarn
        case .alert: .statusAlert
        }
    }

    static func window(_ tier: MonitorTier) -> UInt64 {
        switch tier {
        case .live: MonitorTier.liveWindow
        case .hour: 3_600_000
        case .day: 86_400_000
        }
    }

    private static func axis(_ axis: MonitorAxis) -> [String] {
        [axis.topText, axis.halfText]
    }

    private static func shown(_ text: String) -> String {
        text.isEmpty ? dash : text
    }

    private static func value(_ text: String, _ level: MonitorLevel, _ permille: UInt16?, alarm: MonitorLevel = .normal) -> Value {
        Value(text: shown(text), level: level, fraction: permille.map { Double($0) / 1000 }, alarm: alarm)
    }

    static func agent(_ connection: String, _ agent: MonitorAgent) -> Agent {
        let actions = agentActions(state: agent.state, failed: agent.failed)
        return Agent(
            connection: connection, text: agent.text, detail: agent.detail, note: agent.note.isEmpty ? nil : agent.note, actions: actions,
            busy: agentBusy(state: agent.state, failed: agent.failed), failed: agent.failed
        )
    }

    private static func rate(_ rate: MonitorRate) -> Rate {
        Rate(name: rate.name, first: rate.firstText, second: rate.secondText)
    }
}
