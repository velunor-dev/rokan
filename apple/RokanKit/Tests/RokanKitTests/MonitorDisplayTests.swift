import RokanCore
import RokanKit
@testable import RokanViews
import Testing

struct MonitorDisplayTests {
    private let target = SessionTarget.ssh(connection: "c1", name: "web")
    private let network = MonitorAxis(top: 2048, topText: "network-top", halfText: "network-half")
    private let io = MonitorAxis(top: 4096, topText: "io-top", halfText: "io-half")

    private func rate(_ name: String, _ first: UInt64, _ second: UInt64) -> MonitorRate {
        MonitorRate(name: name, first: first, second: second, firstText: "\(name)-first", secondText: "\(name)-second")
    }

    private func filesystem(_ path: String, _ permille: UInt16, level: MonitorLevel = .normal) -> MonitorFilesystem {
        MonitorFilesystem(
            displayName: path, path: path, total: 1000, used: UInt64(permille), available: 1000 - UInt64(permille), permille: permille,
            usedText: "\(path)-used", availableText: "\(path)-available", percentText: "\(path)-usage",
            shareText: "\(path)-share", level: level
        )
    }

    private func core(_ id: UInt32, _ permille: UInt16) -> MonitorCore {
        MonitorCore(id: id, permille: permille, percentText: "core\(id)-text")
    }

    private func host(_ connection: String = "c1", status: MonitorStatus = .live, sentence: String = "") -> HostMonitor {
        HostMonitor(
            gpus: [], containers: [],
            usage: HostUsage(
                connection: connection, status: status, cpu: 250, memory: 500, disk: 600, cpuLevel: .normal,
                memoryLevel: .normal, diskLevel: .normal, cpuReadingLevel: .normal, memoryReadingLevel: .normal,
                diskReadingLevel: .normal, cpuText: "cpu-text", memoryText: "memory-usage-text",
                diskText: "disk-usage-text", loadText: "load-usage-text", networkText: "network-text",
                uptimeText: "uptime-text", latency: nil, latencyText: "", osText: "", osShortText: "", distroId: "", kernelText: "", note: sentence
            ),
            seq: 7, at: 1_000_000, cores: [core(0, 750), core(2, 250)], memoryTotal: 8192, memoryUsed: 4096, swapTotal: 2048,
            swapUsed: 512, load: [12, 34, 56], uptime: 3600, swap: 250, swapLevel: .normal, rx: 1024, tx: 512, read: 3072, written: 1024,
            interfaces: [rate("wlan0", 1000, 500), rate("eth0", 24, 12)], virtualInterfaces: [rate("docker0", 7, 7)],
            disks: [rate("sdb", 3000, 1000), rate("nvme0n1", 72, 24)],
            filesystems: [filesystem("/var", 600), filesystem("/", 300), filesystem("/data", 950)],
            text: MonitorText(
                status: sentence, cpu: "cpu-text", load: "load-text",
                memory: "memory-text", swap: "swap-text", uptime: "uptime-text", rx: "rx-text", tx: "tx-text",
                read: "read-text", written: "written-text"
            ),
            agent: nil, items: []
        )
    }

    private func point(_ at: UInt64, gap: Bool = false) -> MonitorPoint {
        MonitorPoint(
            at: at, gap: gap, gpu: nil, cpu: 250, cpuMax: 730, memory: 500, memoryMax: 600, swap: 250, swapMax: 300, load: 12,
            loadMax: 34, rx: 1024, rxMax: 1536, tx: 512, txMax: 768, read: 3072, readMax: 3584, written: 1024,
            writtenMax: 2048
        )
    }

    private func make(
        _ target: SessionTarget?, enabled: Bool = true, followed: String? = "c1", host: HostMonitor?,
        points: [MonitorPoint] = [], tier: MonitorTier = .live
    ) -> MonitorDisplay {
        MonitorDisplay.make(
            target: target, localId: "local", enabled: enabled, followed: followed, host: host, points: points, tier: tier,
            network: network, io: io
        )
    }

    private func live(
        _ host: HostMonitor, points: [MonitorPoint] = [], tier: MonitorTier = .live
    ) throws -> MonitorDisplay.Live {
        let state = make(target, host: host, points: points, tier: tier).state
        guard case .live(let live) = state else { return try #require(nil as MonitorDisplay.Live?, "\(state)") }
        return live
    }

    @Test func noTerminalShowsNoneAndLocalWaitsForItsOwnHost() {
        #expect(make(nil, host: host()).state == .none)
        #expect(make(.local, host: host()).state == .waiting)
        #expect(make(target, followed: "c1", host: host("c2")).state == .waiting)
        #expect(make(.ssh(connection: "c2", name: "db"), followed: "c1", host: host("c2")).state == .waiting)
        #expect(MonitorDisplay.connection(of: target) == "c1")
        #expect(MonitorDisplay.connection(of: .local, localId: "local") == "local")
        #expect(MonitorDisplay.connection(of: nil) == nil)
    }

    @Test func theFirstReadingWaitsAndTheHostCanReportAFailure() {
        var starting = host(status: .starting, sentence: "Reading")
        let paused = host(status: .paused, sentence: "Paused")
        let unsupported = host(status: .unsupported, sentence: "Unsupported")
        #expect(make(target, host: starting).state == .waiting)
        let item = MonitorItem(id: "host", updating: false, staleSeconds: 0, failedAt: 123, reason: "Failed", detail: "Timeout")
        starting.items = [item]
        #expect(make(target, host: starting).state == .failure(item, "c1"))
        #expect(make(target, host: paused).state == .status("Paused"))
        #expect(make(target, host: unsupported).state == .status("Unsupported"))
    }

    @Test func linuxAgentActionsSurviveCollectorFailures() {
        for state in [MonitorAgentState.upgrading, .running] {
            var source = host(status: .starting, sentence: "Reading")
            source.usage.distroId = "ubuntu"
            source.agent = MonitorAgent(state: state, text: "agent", detail: nil, note: "Failed", failed: true, others: 0)
            let actions: [MonitorDisplay.AgentAction] = state == .running ? [.uninstall] : [.retry, .uninstall]
            source.items = [MonitorItem(id: "host", updating: false, staleSeconds: 0, failedAt: 123, reason: "Failed", detail: "Timeout")]
            #expect(make(target, host: source).recovery?.actions == actions)
            source.items = []
            #expect(make(target, host: source).recovery?.actions == actions)
            source.usage.status = .paused
            #expect(make(target, host: source).recovery?.actions == actions)
        }
    }

    @Test func installedAgentSurvivesMonitorFailure() {
        var source = host(status: .unsupported, sentence: "Unsupported")
        source.agent = MonitorAgent(
            state: .running, text: "Running", detail: nil, note: "", failed: false, others: 0
        )
        #expect(make(target, host: source).recovery == nil)
        source.usage.distroId = "macos"
        #expect(make(target, host: source).recovery == nil)
        source.items = [MonitorItem(id: "host", updating: false, staleSeconds: 0, failedAt: 123, reason: "Failed", detail: "Timeout")]
        source.agent?.state = .stopped
        #expect(make(target, host: source).recovery?.actions == [.reinstall])
    }

    @Test func unsupportedAgentSurvivesHostFailure() {
        var source = host(status: .unsupported, sentence: "Unsupported")
        source.agent = MonitorAgent(
            state: .unsupported, text: "Agent unavailable on Darwin", detail: nil, note: "", failed: false, others: 0
        )
        var item = MonitorItem(id: "host", updating: false, staleSeconds: 0, failedAt: 123, reason: "Unsupported", detail: "Darwin")
        source.items = [item]
        item.reason += "\nAgent unavailable on Darwin"
        #expect(make(target, host: source).state == .failure(item, "c1"))
        source.items = []
        #expect(make(target, host: source).state == .status("Unsupported\nAgent unavailable on Darwin"))
    }

    @Test func loadDoesNotInheritCPUFailure() throws {
        var source = host()
        source.items = [MonitorItem(id: "cpu", updating: false, staleSeconds: 0, failedAt: 123, reason: "Failed", detail: "stat")]
        let reading = try live(source)
        #expect(reading.item(for: "cpu")?.failedAt == 123)
        #expect(reading.item(for: "load") == nil)
        #expect(reading.load == "load-text")
        source.text.load = ""
        source.usage.loadText = ""
        #expect(try live(source).load == MonitorDisplay.dash && live(source).minuteLoad == nil)
    }

    @Test func aLiveHostCarriesEveryText() throws {
        let live = try live(host())
        #expect(live.note == "")
        #expect(live.cpu == MonitorDisplay.Value(text: "cpu-text", level: .normal, fraction: 0.25))
        #expect(live.load == "load-text")
        #expect(live.minuteLoad == "load-usage-text")
        #expect(live.memoryPercent == "memory-usage-text")
        #expect(
            live.cores == [core(0, 750), core(2, 250)]
        )
        #expect(live.memory == MonitorDisplay.Value(text: "memory-text", level: .normal, fraction: 0.5))
        #expect(live.swap == MonitorDisplay.Value(text: "swap-text", level: .normal, fraction: 0.25))
        #expect([live.rx, live.tx, live.read, live.written] == ["rx-text", "tx-text", "read-text", "written-text"])
        #expect(live.interface == "wlan0")
        #expect(
            live.others == [
                MonitorDisplay.Rate(name: "eth0", first: "eth0-first", second: "eth0-second"),
                MonitorDisplay.Rate(name: "docker0", first: "docker0-first", second: "docker0-second"),
            ]
        )
        #expect(
            live.disks == [
                MonitorDisplay.Rate(name: "sdb", first: "sdb-first", second: "sdb-second"),
                MonitorDisplay.Rate(name: "nvme0n1", first: "nvme0n1-first", second: "nvme0n1-second"),
            ]
        )
        #expect(
            live.filesystems == [("/var", 0.6), ("/", 0.3), ("/data", 0.95)].map {
                MonitorDisplay.Disk(
                    path: $0, used: "\($0)-used", available: "\($0)-available", usage: "\($0)-usage", share: "\($0)-share",
                    fraction: $1, level: .normal
                )
            }
        )
        #expect(live.networkAxis == ["network-top", "network-half"])
        #expect(live.ioAxis == ["io-top", "io-half"])
    }

    @Test func theOnlyPhysicalInterfaceNamesTheNetwork() throws {
        var one = host()
        one.interfaces = [rate("ens5", 10, 10)]
        let live = try live(one)
        #expect(live.interface == "ens5")
        #expect(live.others == [MonitorDisplay.Rate(name: "docker0", first: "docker0-first", second: "docker0-second")])
    }

    @Test func aSlowHostHasItsNote() throws {
        #expect(try live(host(status: .slow, sentence: "Every 5 s")).note == "Every 5 s")
    }

    @Test func missingValuesShowADash() throws {
        var first = host()
        first.usage.cpu = nil
        first.rx = nil
        first.tx = nil
        first.text.cpu = ""
        first.text.rx = ""
        first.text.tx = ""
        let live = try live(first)
        #expect(MonitorDisplay.dash == "\u{2014}")
        #expect(live.cpu == MonitorDisplay.Value(text: MonitorDisplay.dash, level: .normal, fraction: nil))
        #expect([live.rx, live.tx] == [MonitorDisplay.dash, MonitorDisplay.dash])
    }

    @Test func aHostWithoutSwapHasNoSwapRow() throws {
        var bare = host()
        bare.swap = nil
        bare.text.swap = ""
        #expect(try live(bare).swap == nil)
    }

    @Test func aSingleDiskDoesNotRepeatTheTotals() throws {
        var source = host()
        source.disks = [rate("sda", 3000, 1000)]
        let display = try live(source)
        #expect(display.disks.isEmpty)
        #expect(display.read == source.text.read)
        #expect(display.written == source.text.written)
    }

    @Test func aHostWithoutCapacityHasNoTable() throws {
        var bare = host()
        bare.filesystems = []
        bare.interfaces = []
        bare.disks = []
        let live = try live(bare)
        #expect(live.filesystems.isEmpty)
        #expect(live.interface == nil)
        #expect(live.disks.isEmpty)
    }

    @Test func levelsComeFromTheModel() throws {
        var hot = host()
        (hot.usage.cpuLevel, hot.usage.cpuReadingLevel) = (.alert, .high)
        (hot.usage.memoryLevel, hot.usage.memoryReadingLevel) = (.high, .alert)
        hot.filesystems[2].level = .alert
        let live = try live(hot)
        #expect(live.cpu.level == .high)
        #expect(live.memory.level == .alert)
        #expect([live.cpu.alarm, live.memory.alarm] == [.alert, .high])
        #expect(live.swap?.level == .normal)
        #expect(live.filesystems.map(\.level) == [.normal, .normal, .alert])
        #expect(live.cpuChart.above.map(\.color) == [.chartBlue])
        #expect(MonitorDisplay.color(.normal) == .text)
        #expect(MonitorDisplay.color(.high) == .statusWarn)
        #expect(MonitorDisplay.color(.alert) == .statusAlert)
    }

    @Test func orderIsKept() throws {
        let live = try live(host())
        #expect(live.others.map(\.name) == ["eth0", "docker0"])
        #expect(live.disks.map(\.name) == ["sdb", "nvme0n1"])
        #expect(live.filesystems.map(\.path) == ["/var", "/", "/data"])
    }

    @Test func theCpuChartHasOneLineLiveAndTwoOnHour() throws {
        let points = [point(940_000), point(1_000_000)]
        let second = try live(host(), points: points).cpuChart
        #expect(second.above == [Chart.Series(values: [25, 25], color: .chartBlue, dashed: false)])
        #expect(second.below.isEmpty)
        #expect(second.top == 100)
        #expect(second.end == 1_000_000)
        #expect(second.times == [940_000, 1_000_000])
        #expect(second.window == 180_000)
        let minute = try live(host(), points: points, tier: .hour).cpuChart
        #expect(
            minute.above == [
                Chart.Series(values: [25, 25], color: .chartBlue, dashed: false),
                Chart.Series(values: [73, 73], color: .textTertiary, dashed: true),
            ]
        )
        #expect(minute.window == 3_600_000)
        #expect(try live(host(), points: points, tier: .day).cpuChart.window == 86_400_000)
        #expect(MonitorDisplay.window(.live) == 180_000)
        #expect(MonitorDisplay.window(.hour) == 3_600_000)
        #expect(MonitorDisplay.window(.day) == 86_400_000)
    }

    @Test func theRateChartsShareAnAxisAndPreservePeaks() throws {
        let points = [point(1_000_000)]
        let second = try live(host(), points: points)
        #expect(second.networkChart.top == 2048)
        #expect(
            second.networkChart.above == [
                Chart.Series(values: [1024], color: .chartBlue, dashed: false),
                Chart.Series(values: [512], color: .chartTeal, dashed: false),
            ]
        )
        #expect(second.ioChart.top == 4096)
        #expect(
            second.ioChart.above == [
                Chart.Series(values: [3072], color: .chartBlue, dashed: false),
                Chart.Series(values: [1024], color: .chartTeal, dashed: false),
            ]
        )
        #expect(second.networkChart.below.isEmpty && second.ioChart.below.isEmpty)
        let day = try live(host(), points: points, tier: .day)
        #expect(
            day.networkChart.above == [
                Chart.Series(values: [1024], color: .chartBlue, dashed: false),
                Chart.Series(values: [1536], color: .textTertiary, dashed: true),
                Chart.Series(values: [512], color: .chartTeal, dashed: false),
                Chart.Series(values: [768], color: .textTertiary, dashed: true),
            ]
        )
        #expect(
            day.ioChart.above == [
                Chart.Series(values: [3072], color: .chartBlue, dashed: false),
                Chart.Series(values: [3584], color: .textTertiary, dashed: true),
                Chart.Series(values: [1024], color: .chartTeal, dashed: false),
                Chart.Series(values: [2048], color: .textTertiary, dashed: true),
            ]
        )
    }

    @Test func aGapInThePointsReachesTheChart() throws {
        var missing = point(990_000)
        missing.cpu = nil
        let points = [point(980_000), missing, point(995_000, gap: true), point(1_000_000)]
        let live = try live(host(), points: points)
        for chart in [live.cpuChart, live.networkChart, live.ioChart] {
            #expect(chart.gaps == [false, false, true, false])
            #expect(chart.times == [980_000, 990_000, 995_000, 1_000_000])
        }
        #expect(live.cpuChart.above.map(\.values) == [[25, nil, 25, 25]])
    }

    @Test func theAgentRowFollowsTheHost() throws {
        #expect(try live(host()).agent == nil)
        let failure = MonitorAgent(state: .upgrading, text: "Running", detail: nil, note: "Failed", failed: true, others: 2)
        let retry = MonitorDisplay.agent("c1", failure)
        #expect(retry.actions == [.retry, .uninstall])
        #expect(!retry.busy && retry.note == "Failed")
        var noted = host(status: .slow, sentence: "Every 5 s")
        noted.agent = MonitorAgent(
            state: .running, text: "agent-running", detail: nil, note: "agent-note", failed: false, others: 0
        )
        #expect(try live(noted).agent == nil)
        noted.agent?.failed = true
        #expect(try live(noted).agent?.note == "agent-note")
        #expect(try live(noted).agent?.actions == [.uninstall])
    }
}
