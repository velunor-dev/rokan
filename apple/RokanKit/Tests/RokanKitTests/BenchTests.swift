import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private final class BenchStub: ScriptedStub<BenchSnapshot>, BenchProtocol, @unchecked Sendable {
    let network: Bool

    init(_ network: Bool) {
        self.network = network
        super.init(BenchSnapshot(entries: []))
    }

    func availability(connection: String) -> BenchAvailability { .ready }
    func defaultDir(connection: String) -> String { "~/.cache/rokan-bench" }
    func history(connection: String) -> [BenchRecord] { [] }
    func compare(connection: String) -> BenchComparison { BenchComparison(hosts: [], notes: []) }
    func table(recordIds: [Int64]) -> [BenchRow] { [] }
    func reportText(recordId: Int64) -> String { "" }
    func reportsText(recordIds: [Int64]) -> String { "" }
    func snapshot() -> BenchSnapshot { record("snapshot") { $0 } }

    func options(connection: String, net: Bool) -> BenchOptions {
        BenchOptions(cpu: true, memory: true, disk: true, net: net, dir: defaultDir(connection: connection))
    }

    func start(connection: String, items: [BenchItem], dir: String) async throws {
        Issue.record("Unexpected legacy start")
    }

    func startOptions(connection: String, options: BenchOptions) async throws {
        #expect(!options.cpu && options.disk && options.memory && options.net == network)
        record("start \(connection) \(options.dir)") {
            $0.entries = [BenchEntry(connection: connection, state: .running(stage: .memory, fraction: 0.4, stageText: "Memory"),
                                     phases: [], remaining: "")]
        }
    }

    func cancel(connection: String) {
        record("cancel \(connection)") { $0.entries = [BenchEntry(connection: connection, state: .cancelled, phases: [], remaining: "")] }
    }
}

@MainActor struct BenchTests {
    let remote = Fixture.Showcase.hosts[0]

    private func benchWindow(_ scenario: MockScenario) async throws -> (Fixture, Stores, NSWindow) {
        let (fixture, stores) = try await Fixture.stores(scenario)
        let frame = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 1000, height: 900), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        AX.enable(true)
        return (fixture, stores, frame)
    }

    @Test func benchmarkHistoryShowsComparableResultsAndCopiesTheReport() async throws {
        let (fixture, _, frame) = try await benchWindow(.management)
        defer { AX.enable(false); fixture.close(frame) }
        let history = fixture.model.bench.history(remote)
        let record = try #require(history.first)
        let view = BenchResult(name: "prod-web-01", record: record, history: history) {}
            .environment(fixture.model).environment(fixture.model.settings)
        frame.contentView = NSHostingView(rootView: view)
        try await fixture.waitUntil(laying: frame.contentView) { AX.find("bench-result-copy", in: frame) != nil }
        let text = AX.texts(in: frame).joined(separator: " ")
        #expect(text.contains("TCP") && text.contains("1,282 Mbps") && text.contains("570 Mbps"))
        let cells = AX.elements("bench-latency", in: frame)
        for row in record.latency {
            #expect(cells.contains { [AX.name($0), AX.value($0)].contains("\(row.regionText) \(row.msText)") })
        }
        let rows = BenchResult.rows(record, history: history)
        #expect(rows.first?.delta == record.lines.first?.deltaText && rows.first?.previous == history[2].lines.first?.valueText)
        #expect(rows.suffix(2).allSatisfy { $0.previous == MonitorDisplay.dash && $0.delta == nil })
        var old = history[2]
        old.at = 129_600
        #expect(BenchResult.previousTitle(old) == L("ui-bench-previous") + " 1970-01-02")
        #expect(BenchResult.rows(record, history: [record, history[1]]).allSatisfy { $0.delta == nil && $0.previous == nil })
        let store = fixture.model.bench
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        store.copy([record.id], to: SystemPasteboard(name: board.name))
        let report = try #require(board.string(forType: .string))
        #expect(report == fixture.app.bench().reportText(recordId: record.id) && !report.contains("deploy@"), "Copy the displayed result without the login")
        try await fixture.app.hosts().reload()
        let second = try #require(store.history(Fixture.Showcase.hosts[1]).first)
        store.copy([record.id, second.id], to: SystemPasteboard(name: board.name))
        let combined = try #require(board.string(forType: .string))
        let parts = combined.components(separatedBy: "\n\n")
        try #require(parts.count == 2)
        #expect(parts[0].contains(L("bench-region-hangzhou") + "  " + L("bench-latency-timeout")))
        let missing = parts[1].components(separatedBy: "\n")
        for label in [L("bench-net-down"), L("bench-net-up")] + record.latency.map(\.regionText) {
            #expect(missing.contains(label + "  " + MonitorDisplay.dash))
        }
        #expect(!fixture.app.bench().reportText(recordId: second.id).contains("Cloudflare"))
        #expect(combined.contains("prod-web-01"))
        #expect(!combined.contains("deploy"))
    }

    @Test func availabilitySelectsTheActionAndExplainsRootAccess() async throws {
        let (fixture, stores, frame) = try await benchWindow(.management)
        defer { AX.enable(false); fixture.close(frame) }
        let history = fixture.model.bench.history(remote)
        #expect(history.count == 3 && history[0].configuration.contains("AMD EPYC"))
        #expect(history[0].multiplier?.contains("×") == true)
        #expect(BenchGroup.action(.ready) == .start)
        #expect(BenchGroup.action(.running) == .progress && BenchGroup.action(.needsAgent) == .install)
        #expect(BenchGroup.action(.needsUpdate) == .update && BenchGroup.action(.unsupported) == .unsupported)
        #expect(BenchGroup.action(.offline) == .offline)

        let window = WindowState()
        #expect(fixture.app.mockAgent(connection: remote, mode: .running))
        stores.sessions.connect(connection: remote)
        try await fixture.waitUntil(seconds: 10) { fixture.model.bench.availability(remote) == .ready }
        let group = BenchGroup(connection: remote).environment(window).environment(fixture.model)
            .environment(stores.monitor).environment(stores.hosts).environment(fixture.model.settings)
        for (button, target) in [("bench-open", "bench-start"), ("bench-history-0", "bench-result-copy"), ("bench-compare", "bench-compare-copy")] {
            frame.contentView = NSHostingView(rootView: group)
            try await fixture.waitUntil(laying: frame.contentView) { AX.find(button, in: frame) != nil }
            AX.press(try #require(AX.find(button, in: frame)))
            try await fixture.waitUntil { window.bench != nil }
            let request = try #require(window.bench)
            #expect(request.connection == remote && request.name == "prod-web-01")
            let flow = BenchFlow(request: request).environment(fixture.model).environment(fixture.model.settings)
                .environment(stores.monitor).environment(stores.hosts)
            frame.contentView = NSHostingView(rootView: flow)
            try await fixture.waitUntil(laying: frame.contentView) { AX.find(target, in: frame).map(AX.enabled) == true }
            window.bench = nil
        }

        try await stores.monitor.setEnabled(false)
        for (index, availability, label) in [
            (1, BenchAvailability.needsAgent, "ui-manage-install"), (13, .needsUpdate, "monitor-agent-reinstall"),
            (14, .needsAgent, "monitor-agent-authorize"), (2, .needsUpdate, "monitor-agent-retry"),
        ] {
            let id = Fixture.Showcase.hosts[index]
            stores.sessions.connect(connection: id)
            try await fixture.waitUntil(seconds: 8) { fixture.model.bench.availability(id) == availability }
            let view = BenchUnavailable(action: BenchGroup.action(availability), connection: id)
                .environment(stores.monitor).environment(fixture.model.settings)
            frame.contentView = NSHostingView(rootView: view)
            try await fixture.waitUntil(laying: frame.contentView) { AX.texts(in: frame).contains(L(label)) }
            let texts = AX.texts(in: frame)
            #expect(texts.contains(L("monitor-agent-root-note")) == [1, 14].contains(index), "Explain access before the agent is first installed")
            #expect(texts.contains(L("ui-bench-install")) == (index == 1) && !texts.contains(L("monitor-agent-absent")))
        }
    }

    @Test func previewNetworkIsCheckedOnFirstRender() async throws {
        let (fixture, stores, frame) = try await benchWindow(.showcase)
        defer { AX.enable(false); fixture.close(frame) }
        let state = WindowState()
        state.previewBench = true
        let local = stores.monitor.localId
        let group = BenchGroup(connection: local).environment(state).environment(fixture.model)
            .environment(stores.monitor).environment(stores.hosts).environment(fixture.model.settings)
        frame.contentView = NSHostingView(rootView: group)
        try await fixture.waitUntil(laying: frame.contentView) { AX.find("bench-open", in: frame) != nil }
        let button = try #require(AX.find("bench-open", in: frame))
        #expect(fixture.model.bench.history(local).isEmpty)
        AX.press(button)
        try await fixture.waitUntil { state.bench != nil }
        let request = try #require(state.bench)
        frame.contentView = NSHostingView(rootView: BenchFlow(request: request).environment(fixture.model)
            .environment(fixture.model.settings).environment(stores.monitor))
        try await fixture.waitUntil(laying: frame.contentView) { AX.find("bench-net", in: frame) != nil }
        let net = try #require(AX.find("bench-net", in: frame))
        #expect(AX.value(net) == "1")
        func warning(_ seconds: String, network: Bool) -> Bool {
            AX.texts(in: frame).contains { $0.contains(seconds) && $0.contains("256 MB") && $0.contains("Cloudflare") == network }
        }
        #expect(warning("35", network: true))
        AX.press(try #require(AX.find("bench-net", in: frame)))
        try await fixture.waitUntil(laying: frame.contentView) { warning("20", network: false) }
        AX.press(try #require(AX.find("bench-net", in: frame)))
        try await fixture.waitUntil(laying: frame.contentView) { AX.find("bench-net", in: frame).map(AX.value) == "1" }
    }

    @Test func benchmarkProbeRefreshesWithoutMonitoring() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        try await stores.monitor.setEnabled(false)
        for (index, mode, expected) in [(0, MockAgentMode.running, BenchAvailability.ready), (1, .absent, .needsAgent), (2, .stale, .ready)] {
            let id = Fixture.Showcase.hosts[index]
            #expect(fixture.app.mockAgent(connection: id, mode: mode))
            stores.sessions.connect(connection: id)
            try await fixture.waitUntil { stores.sessions.snapshot.sessions.count == index + 1 }
            try await Task.sleep(for: .milliseconds(150))
            var refresh: UInt64?
            try await fixture.waitUntil {
                guard refresh != stores.monitor.agentVersion else { return false }
                refresh = stores.monitor.agentVersion
                return fixture.model.bench.availability(id) == expected
            }
        }
    }

    @Test func comparisonChecksMatchTheDisplayedColumns() async throws {
        let (fixture, stores, frame) = try await benchWindow(.management)
        defer { AX.enable(false); fixture.close(frame) }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let view = BenchCompare(connection: remote).environment(fixture.model).environment(fixture.model.settings)
            .environment(stores.monitor).environment(stores.hosts)
        frame.contentView = NSHostingView(rootView: view)
        try await fixture.waitUntil(laying: frame.contentView) { AX.find("bench-compare-copy", in: frame).map(AX.enabled) == true }
        func checks() -> [NSObject] {
            AX.all(in: frame).filter { AX.get($0, "accessibilityRole", legacy: "AXRole") as? String == "AXCheckBox" }
        }
        let checked = checks().filter { AX.value($0) == "1" }
        #expect(checked.count == 3)
        #expect(checks().contains { !AX.enabled($0) })
        AX.press(try #require(checked.first))
        try await fixture.waitUntil(laying: frame.contentView) {
            checks().filter { AX.value($0) == "1" }.count == 2
        }
    }

    @Test(arguments: [false, true]) func progressShowsTheStageAndCancelStops(network: Bool) async throws {
        let events = ManualBridge()
        let stub = BenchStub(network)
        let store = BenchStore(stub, bridge: events.bridge)
        var options = store.options(remote)
        options.cpu = false
        options.net = network
        if !network { options.dir = "/data/bench folder" }
        try await store.start(remote, options: options)
        if !network { #expect(stub.count("start \(remote) /data/bench folder") == 1) }
        events.notify(.monitor)
        #expect(store.state(remote) == .running(stage: .memory, fraction: 0.4, stageText: "Memory"))
        store.cancel(remote)
        events.notify(.monitor)
        #expect(store.state(remote) == .cancelled)
    }

    @Test func monitorPanelMarksTheBenchingHost() {
        var reading = host(remote, seq: 1)
        #expect(!LiveMonitor.isBenching(reading, connection: remote))
        reading.benching = true
        #expect(LiveMonitor.isBenching(reading, connection: remote))
        #expect(!LiveMonitor.isBenching(reading, connection: Fixture.Showcase.hosts[1]))
    }
}
