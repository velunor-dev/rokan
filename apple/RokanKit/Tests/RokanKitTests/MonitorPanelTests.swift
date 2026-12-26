// Monitor panel tests cover focus changes, layout and agent controls.
// A notice can precede SwiftUI's focus update. Distinct readings and histories expose mixed-host displays.
import AppKit
import Foundation
import Observation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Observable private final class Mounts {
    var panels: [Int]
    var appeared = 0
    var disappeared = 0

    init(_ panels: [Int]) {
        self.panels = panels
    }
}

private struct Mounted: View {
    let mounts: Mounts

    var body: some View {
        VStack(spacing: 0) {
            ForEach(mounts.panels, id: \.self) { _ in
                MonitorPanel()
                    .onAppear { mounts.appeared += 1 }
                    .onDisappear { mounts.disappeared += 1 }
            }
        }
    }
}

@MainActor private struct Scene: HostedScene {
    let fixture: Fixture
    let sessions: SessionsStore
    let rig: MonitorRig
    let window: WindowState
    let mounts: Mounts
    let hosting: NSView
    let frame: NSWindow

    static let a = Fixture.Showcase.hosts[0]
    static let b = Fixture.Showcase.hosts[1]

    static func make(seq: UInt64 = 5, points: [MonitorPoint] = [point(1_000)]) async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.showcase)
        let sessions = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        sessions.connect(connection: a)
        let rig = MonitorRig()
        rig.stub.script {
            $0.hosts = [host(a, seq: seq, cpu: 100)]
            $0.histories = [MonitorHistory(points: points, cursor: seq)]
        }
        let window = WindowState()
        let mounts = Mounts([0])
        let root = Mounted(mounts: mounts)
            .environment(fixture.model).environment(fixture.model.settings).environment(window).environment(sessions).environment(rig.store)
            .environment(ProcessesRig().store)
        let hosting = NSHostingView(rootView: AnyView(root))
        hosting.sizingOptions = []
        let frame = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 320, height: 700), styleMask: [.titled], backing: .buffered, defer: false
        )
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        let scene = Scene(
            fixture: fixture, sessions: sessions, rig: rig, window: window, mounts: mounts, hosting: hosting, frame: frame
        )
        try await scene.until { rig.store.connection == a }
        return scene
    }

    func close() { fixture.close(frame) }

    var store: MonitorStore { rig.store }

    var display: MonitorDisplay { MonitorPanel.display(focused: sessions.focusedSession?.target, store: store) }

    func focusB() {
        sessions.connect(connection: Self.b)
        #expect(MonitorDisplay.connection(of: sessions.focusedSession?.target) == Self.b)
    }
}

private func cpu(_ at: UInt64, _ permille: UInt16) -> MonitorPoint {
    var sample = point(at)
    sample.cpu = permille
    return sample
}

@MainActor struct MonitorPanelTests {
    private let ssh = SessionTarget.ssh(connection: "c", name: "web")

    @Test func theFocusedSshConnectionIsFollowedUnlessHiddenOrOff() {
        #expect(MonitorFollow.target(focused: ssh, enabled: true, visible: true) == "c")
        #expect(MonitorFollow.target(focused: ssh, enabled: true, visible: false) == nil)
        #expect(MonitorFollow.target(focused: ssh, enabled: false, visible: true) == nil)
        #expect(MonitorFollow.target(focused: nil, enabled: true, visible: true) == nil)
    }

    @Test func localTerminalFollowsTheLocalHost() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.sessions.openLocal()
        let local = s.rig.stub.localId()
        try await s.until { s.store.connection == local }
        #expect(MonitorFollow.target(focused: .local, enabled: true, visible: true, localId: local) == local)
        s.store.watchLocal(visible: true)
        s.focusB()
        try await s.until { s.store.connection == Scene.b }
        s.store.watchLocal(visible: true)
        #expect(s.rig.stub.calls.filter { $0.hasPrefix("watchLocal") } == ["watchLocal true"])
    }

    @Test func localSamplingFollowsVisibilityAndLocalTerminals() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let monitor = stores.monitor
        monitor.watchLocal(visible: true)
        #expect(monitor.localUsage == nil)
        let id = stores.sessions.openLocal()
        try await fixture.waitUntil { monitor.localUsage != nil }
        monitor.watchLocal(visible: false)
        try await fixture.waitUntil { monitor.localUsage == nil }
        monitor.watchLocal(visible: true)
        try await fixture.waitUntil { monitor.localUsage != nil }
        stores.sessions.closeSession(session: id)
        try await fixture.waitUntil { monitor.localUsage == nil }
    }

    @Test func failedMacMonitorKeepsRetryWithoutTheRunningAgent() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = try await Scene.make()
        defer { scene.close() }
        var reading = host(Scene.a, seq: 5)
        reading.usage.distroId = "macos"
        reading.usage.status = .unsupported
        reading.agent = MonitorAgent(
            state: .running, text: "Running", detail: nil, note: "", failed: false, others: 0
        )
        reading.items = [MonitorItem(id: "host", updating: false, staleSeconds: 0, failedAt: 123, reason: "Failed", detail: "Timeout")]
        scene.rig.stub.script { $0.hosts = [reading] }
        scene.rig.notify()
        try await scene.until { AX.find("monitor-retry-host", in: scene.frame) != nil }
        #expect(AX.find("monitor-agent-uninstall", in: scene.frame) == nil)
    }

    @Test func gpuSectionOnlyWhenGpusExist() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let s = try await Scene.make()
        defer { s.close() }
        #expect(AX.find("monitor-gpu", in: s.frame) == nil)
        var sample = point(2_000)
        sample.gpu = 370
        var reading = host(Scene.a, seq: 6, cpu: 100)
        reading.gpus = [(87, MonitorLevel.high), (94, .alert)].map { percent, level in
            HostGpu(name: "GPU \(percent)", busy: UInt16(percent * 10), level: level, vramUsed: nil, vramTotal: nil, busyText: "\(percent)%", vramText: "")
        }
        reading.gpuMeta = L("ui-monitor-gpu-max", ["value": "94%"])
        s.rig.stub.script {
            $0.hosts = [reading]
            $0.deltas = [MonitorDelta(points: [sample], cursor: 6, reset: false)]
        }
        s.rig.notify()
        try await s.until { AX.find("monitor-gpu", in: s.frame) != nil }
        let state = MonitorPanel.display(focused: s.sessions.focusedSession?.target, store: s.store).state
        guard case .live(let live) = state else { Issue.record("Expected GPU readings"); return }
        #expect(live.gpuChart?.above.map(\.values) == [[nil, 37]])
        #expect(live.gpuChart?.top == 100)
        #expect(AX.find("monitor-gpu-chart", in: s.frame) == nil)
        func toggle() throws {
            let button = AX.all(in: AX.find("monitor-gpu", in: s.frame)).first { AX.get($0, "accessibilityRole") as? String == "AXButton" }
            AX.press(try #require(button))
        }
        try toggle()
        try await s.until { AX.find("monitor-gpu-chart", in: s.frame) != nil }
        let settings = s.fixture.model.settings
        func saved() -> Bool? { settings.layout(page: "terminal")?.sections.first { $0.id == "gpu" }?.collapsed }
        #expect(saved() == false)
        s.mounts.panels = [0, 1]
        try await s.until { AX.elements("monitor-gpu-chart", in: s.frame).count == 2 }
        s.mounts.panels = [1]
        try await s.until { s.mounts.disappeared == 1 }
        for (index, gpu) in reading.gpus.enumerated() {
            let row = try #require(AX.find("monitor-gpu-\(index)", in: s.frame))
            #expect(AX.value(row).contains(gpu.name))
            #expect(AX.value(row).contains(gpu.busyText))
            #expect(AX.value(row).contains(L(index == 0 ? "ui-monitor-high" : "ui-monitor-alert")))
        }
        #expect(AX.find("monitor-gpu-2", in: s.frame) == nil)
        try toggle()
        try await s.until { saved() == true && AX.find("monitor-gpu-chart", in: s.frame) == nil }
        s.rig.stub.script { $0.hosts = [host(Scene.a, seq: 6)] }
        s.rig.notify()
        try await s.until { AX.find("monitor-gpu", in: s.frame) == nil }
    }

    @Test func localSwitchTurnsLocalMonitoringOff() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let s = try await Scene.make()
        defer { s.close() }
        let settings = s.fixture.model.settings
        try await settings.setMonitorLocal(false)
        s.sessions.openLocal()
        try await s.until { AX.find("monitor-local-off", in: s.frame) != nil }
        #expect(s.store.connection == nil)
        AX.press(try #require(AX.find("monitor-local-enable", in: s.frame)))
        try await s.until { settings.monitorLocal && s.store.connection == s.store.localId }
    }

    @Test func anOccludedWindowStopsFollowing() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let a = Scene.a
        #expect(s.rig.stub.count("detail initial") == 1)
        s.window.visible = false
        try await s.until { s.store.connection == nil }
        s.rig.stub.forget()
        s.rig.notify()
        #expect(s.rig.stub.calls == ["summary"])
        s.rig.stub.script {
            $0.hosts = [host(a, seq: 9, cpu: 100)]
            $0.histories = [MonitorHistory(points: [point(5_000)], cursor: 9)]
        }
        s.window.visible = true
        try await s.until { s.store.connection == a }
        #expect(s.rig.stub.count("detail initial") == 1)
        #expect(s.store.points == [point(5_000)])
        s.rig.stub.script {
            $0.hosts = [host(a, seq: 10, cpu: 100)]
            $0.deltas = [MonitorDelta(points: [point(6_000)], cursor: 10, reset: false)]
        }
        s.rig.notify()
        #expect(s.rig.stub.calls.last { $0.hasPrefix("detail") } == "detail 9")
        #expect(s.store.points == [point(5_000), point(6_000)])
    }

    @Test func aFocusChangeAndANoticeInEitherOrderShowTheNewHost() async throws {
        let (a, b) = (Scene.a, Scene.b)
        let ofA = [cpu(1_000, 100), cpu(2_000, 150), cpu(3_000, 200)]
        let ofB = [cpu(7_000, 700), cpu(8_000, 750), cpu(9_000, 800)]
        let seriesOfB: [[Double?]] = [[70, 75, 80]]
        func drawsOnlyB(_ s: Scene) -> Bool {
            guard case .live(let live) = s.display.state else { return true }
            return live.cpu.fraction == 0.7 && live.cpuChart.above.map(\.values) == seriesOfB
                && live.cpuChart.times == ofB.map(\.at)
        }
        func endsOnB(_ s: Scene) {
            #expect(s.store.connection == b)
            #expect(s.store.points == ofB)
            #expect(s.store.host?.usage.connection == b)
            guard case .live(let live) = s.display.state else {
                Issue.record("not live")
                return
            }
            #expect(live.cpu.fraction == 0.7)
            #expect(live.cpuChart.above.map(\.values) == seriesOfB)
            #expect(live.cpuChart.times == ofB.map(\.at))
        }

        let focusFirst = try await Scene.make(seq: 3, points: ofA)
        defer { focusFirst.close() }
        focusFirst.focusB()
        focusFirst.rig.stub.script {
            $0.hosts = [host(a, seq: 4, cpu: 100), host(b, seq: 9, cpu: 700)]
            $0.deltas = [MonitorDelta(points: [cpu(4_000, 250)], cursor: 4, reset: false)]
            $0.histories = [MonitorHistory(points: ofB, cursor: 9)]
        }
        #expect(focusFirst.display.state == .waiting)
        focusFirst.rig.notify()
        #expect(focusFirst.store.host?.usage.connection == a)
        #expect(focusFirst.store.points == ofA + [cpu(4_000, 250)])
        #expect(focusFirst.display.state == .waiting)
        try await focusFirst.until {
            #expect(drawsOnlyB(focusFirst))
            return focusFirst.store.connection == b && focusFirst.store.host != nil
        }
        endsOnB(focusFirst)

        let noticeFirst = try await Scene.make(seq: 3, points: ofA)
        defer { noticeFirst.close() }
        noticeFirst.rig.stub.script {
            $0.hosts = [host(a, seq: 4, cpu: 100)]
            $0.deltas = [MonitorDelta(points: [cpu(4_000, 250)], cursor: 4, reset: false)]
        }
        noticeFirst.rig.notify()
        #expect(noticeFirst.store.points == ofA + [cpu(4_000, 250)])
        noticeFirst.rig.stub.script {
            $0.hosts = [host(b, seq: 9, cpu: 700)]
            $0.histories = [MonitorHistory(points: ofB, cursor: 9)]
        }
        noticeFirst.focusB()
        #expect(noticeFirst.display.state == .waiting)
        try await noticeFirst.until {
            #expect(drawsOnlyB(noticeFirst))
            return noticeFirst.store.connection == b && noticeFirst.store.host != nil
        }
        endsOnB(noticeFirst)
    }

    @Test func currentRatesShareTheHeadingAboveEachPlot() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let s = try await Scene.make()
        defer { s.close() }
        var reading = host(Scene.a, seq: 5)
        reading.text.rx = "1.1 MB/s"
        reading.text.tx = "270 KB/s"
        reading.text.read = "12 MB/s"
        reading.text.written = "20 MB/s"
        s.rig.stub.script { $0.hosts = [reading] }
        s.rig.notify()
        try await s.until { s.store.host?.text.rx == reading.text.rx }
        for (id, first, second) in [("network", "rx", "tx"), ("io", "read", "written")] {
            let plot = try #require(AX.frame("monitor-\(id)-chart", in: s.frame))
            let a = try #require(AX.frame("monitor-\(first)-value", in: s.frame))
            let b = try #require(AX.frame("monitor-\(second)-value", in: s.frame))
            #expect(abs(a.midY - b.midY) <= 0.5)
            #expect(a.midY > plot.maxY && a.midY <= plot.maxY + 32)
            #expect(plot.width == 320)
        }
    }

    @Test func localProcessCPUArrivesAfterTheInitialMemoryReading() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let monitor = stores.monitor
        let processes = stores.processes
        let local = monitor.localId
        let owner = UUID().uuidString
        stores.sessions.openLocal()
        monitor.watchLocal(visible: true)
        monitor.claim(owner, connection: local)
        processes.claim(owner, connection: local)
        defer {
            processes.release(owner)
            monitor.release(owner)
        }
        try await fixture.waitUntil(seconds: 10) { processes.snapshot.connection == local && !processes.rows.isEmpty }
        #expect(processes.allRows.allSatisfy { $0.cpu.isEmpty && $0.cpuPermille == nil })
        #expect(processes.allRows.contains { !$0.memory.isEmpty })
        try await fixture.waitUntil(seconds: 10) { processes.rows.first?.cpu.isEmpty == false }
        let row = try #require(processes.rows.first)
        #expect(row.cpuPermille != nil)

        AX.enable(true)
        defer { AX.enable(false) }
        let summary = ProcessSummary(rows: processes.rows.prefix(1), identifier: "monitor-process")
            .environment(fixture.model.settings)
        let view = NSHostingView(rootView: summary)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 44), styleMask: [], backing: .buffered, defer: false)
        window.contentView = view
        defer { window.contentView = nil }
        try await fixture.waitUntil(laying: view) { AX.texts(in: window).contains { $0.contains(row.cpu) } }
    }

    @Test func lastProcessSectionFillsTheRemainingHeight() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let fixture = try await Fixture.make(Fixture.showcase)
        let rig = ProcessesRig()
        rig.show(listing(Scene.a, .live, (0..<16).map { processRow(String($0)) }))
        let root = DetailSections(page: "terminal", order: DetailOrder(ids: ["cpu", "processes", "gpu"], closed: ["gpu"]),
                                  reorder: { _, _ in }) { id, expanded in
            if id == "processes" {
                TopProcesses(expanded: expanded)
            } else {
                PanelShell(title: id, monitor: true, chartBottom: true, expanded: expanded) {} content: {
                    Color.clear.frame(height: 98)
                }
            }
        }
        .environment(fixture.model.settings).environment(WindowState()).environment(rig.store)
        let view = NSHostingView(rootView: root)
        view.sizingOptions = []
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 320, height: 394), styleMask: [], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        frame.contentView = view
        defer { fixture.close(frame) }
        try await fixture.waitUntil(laying: view) { AX.find("monitor-process-7", in: frame) != nil }
        #expect(AX.find("monitor-process-8", in: frame) == nil)
        frame.setContentSize(NSSize(width: 320, height: 372))
        try await fixture.waitUntil(laying: view) { AX.find("monitor-process-7", in: frame) == nil }
        #expect(AX.find("monitor-process-6", in: frame) != nil)
    }

    @Test func processRowsReserveTheColumnHeaderAndOnlyShowWholeRows() {
        #expect(TopProcesses.rowCount(height: 199, scale: 1) == 8)
        #expect(TopProcesses.rowCount(height: 197, scale: 1) == 7)
        #expect(TopProcesses.rowCount(height: 198, scale: 1.5) == 5)
    }

    @Test func monitorSectionAndGridFollowScale() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        for scale: UInt32 in [80, 100, 150] {
            try await settings.setUiScale(scale)
            let factor = CGFloat(scale) / 100
            let theme = settings.theme
            let section = PanelShell(title: "CPU", meta: "24%", supplement: "1 min load 1.25", monitor: true, expanded: .constant(true)) {
                EmptyView()
            } content: {
                LiveMonitor.usage(theme, "CPU", .init(text: "24%", level: .normal, fraction: 0.24), identifier: "row")
            }
            let size = NSHostingController(rootView: section.environment(settings))
                .sizeThatFits(in: CGSize(width: 400, height: 1000))
            #expect(abs(size.height - (32 + 24 + 1) * factor) < 1)
            let grid = MonitorGrid.plot(size: CGSize(width: 320, height: 96 * factor), scale: factor)
            #expect(grid.minX == 0 && grid.width == 320)
            #expect(grid.minY == 6 * factor)
            #expect(abs(grid.height - 90 * factor) < 0.0001)
            #expect(MonitorGrid.percent == ["100%"])
            #expect(MonitorGrid.guides(in: grid) == [grid.minY, grid.midY])
        }
    }

    @Test func narrowRatesPutEachNumberOnItsOwnLine() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let narrow: CGFloat = 132
        func size(_ view: some View, width: CGFloat) -> CGSize {
            NSHostingController(rootView: view).sizeThatFits(in: CGSize(width: width, height: 1_000))
        }
        let row = LiveMonitor.row(
            theme, MonitorDisplay.Rate(name: "eth0", first: "1.2 MB/s", second: "340 KB/s"),
            captions: (L("ui-monitor-down"), L("ui-monitor-up")), identifier: "row"
        )
        let wide = size(row, width: 600)
        #expect(wide.width <= 600)
        let tight = size(row, width: narrow)
        #expect(tight.width <= narrow)
        #expect(tight.height >= wide.height * 1.9)
    }

    @Test func narrowHeadsAndRowsKeepEveryNumberInBothDensities() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let narrow: CGFloat = 132
        for density in [Density.compact, .standard] {
            try await settings.setDensity(density)
            let theme = settings.theme
            var views: [(String, AnyView)] = []
            for level in [MonitorLevel.normal, .alert] {
                let memory = MonitorDisplay.Value(text: "12.4 GB / 15.6 GB", level: level, fraction: 0.8)
                let disk = MonitorDisplay.Disk(
                    path: "/var/lib/docker", used: "182 GB", available: "41 GB", usage: "82%", share: "182 GB / 223 GB", fraction: 0.82,
                    level: level
                )
                views += [
                    ("memory \(level)", AnyView(LiveMonitor.usage(theme, L("ui-monitor-memory"), memory, identifier: "m"))),
                    ("disk \(level)", AnyView(LiveMonitor.filesystems(theme, [disk]))),
                ]
            }
            for (name, view) in views {
                let sized = NSHostingController(rootView: view.environment(settings))
                let width = sized.sizeThatFits(in: CGSize(width: narrow, height: 1_000)).width
                #expect(width <= narrow, "\(density) \(name): \(width) pt")
            }
        }
    }

    @Test func theRestOfTheNarrowPanelKeepsEveryTextWholeInBothDensities() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let narrow: CGFloat = 132
        func size(_ view: some View, width: CGFloat = 10_000) -> CGSize {
            NSHostingController(rootView: view.environment(settings))
                .sizeThatFits(in: CGSize(width: width, height: 100_000))
        }
        for density in [Density.compact, .standard] {
            try await settings.setDensity(density)
            let theme = settings.theme
            let small = Font(theme.font(.small))
            let full = { MonitorCore(id: $0, permille: 1000, percentText: "100%") }
            let row = size(LiveMonitor.cores(theme, [full(0)]), width: narrow).height
            let tight = size(LiveMonitor.cores(theme, (0..<64).map(full)), width: narrow)
            let wide = size(LiveMonitor.cores(theme, (0..<64).map(full)), width: 600)
            #expect(tight.width <= narrow, "\(density) cores: \(tight.width) pt")
            #expect(tight.height >= 64 * row, "\(density) cores: \(tight.height) pt for rows of \(row) pt")
            #expect(wide.height < 64 * row, "\(density) cores wide: \(wide.height) pt")

            let disk = MonitorDisplay.Disk(
                path: "/", used: "182 GB", available: "41 GB", usage: "82%", share: "182 GB / 223 GB", fraction: 0.82, level: .alert
            )
            let one = size(LiveMonitor.filesystems(theme, [disk]), width: narrow)
            let two = size(LiveMonitor.filesystems(theme, [disk, disk]), width: narrow)
            #expect(one.width <= narrow)
            #expect(one.height == 24)
            #expect(two.height == one.height * 2)
            #expect(size(LiveMonitor.filesystems(theme, []), width: narrow).height == 0)

            let rate = MonitorDisplay.Rate(name: "eth0", first: "1.2 MB/s", second: "340 KB/s")
            let device = size(
                LiveMonitor.row(theme, rate, captions: (L("ui-monitor-down"), L("ui-monitor-up")), identifier: "r"),
                width: narrow
            )
            let down = size(Text(L("ui-monitor-down")).font(small)).width
                + size(Text(verbatim: "1.2 MB/s").font(small)).width
            #expect(device.width <= narrow, "\(density) device: \(device.width) pt")
            #expect(device.width >= down, "\(density) device: \(device.width) pt without captions")
        }
    }

    @Test func monitorRangeAndCPUControlsFitSeparatelyInBothLanguagesAndDensities() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let settings = fixture.model.settings
            let narrow = CGFloat(settings.theme.metrics.detailMin)
            for density in [Density.compact, .standard] {
                try await settings.setDensity(density)
                for language in ["en", "zh-Hans"] {
                    try await settings.setLanguage(.tag(tag: language))
                    let head = PanelShell(title: "CPU 100%", embedded: true, expanded: .constant(true)) {
                        LiveMonitor.cpuHead(cores: .constant(false))
                    } content: { EmptyView() }
                    .fixedSize()
                    let width = NSHostingController(rootView: head.environment(settings))
                        .sizeThatFits(in: CGSize(width: narrow, height: 100_000)).width
                    let range = LiveMonitor.range(settings.theme, .constant(.live))
                    let size = NSHostingController(rootView: range.environment(settings)).view.fittingSize
                    #expect(size.width > 0 && size.width < narrow / 2)
                    #expect(width <= narrow, "\(density) \(language) head: \(width) pt")
                }
            }
        }
    }

    @Test func aFailedTurnOnStaysVisible() async throws {
        let rig = MonitorRig()
        let stub = rig.stub
        let ssh = SessionTarget.ssh(connection: "c", name: "web")
        stub.script { $0.state.enabled = false }
        rig.notify()
        #expect(MonitorPanel.display(focused: ssh, store: rig.store).state == .off)
        stub.script {
            $0.saves = [{
                stub.script { $0.state.enabled = true }
                throw AppError.Failed(message: "disk full")
            }]
        }
        let status = PickStatus()
        MonitorPanel.turnOn(rig.store, status: status)
        _ = try await Fixture.poll(until: .now + .seconds(2), { status.error != nil })
        #expect(stub.count("setEnabled true") == 1)
        let state = MonitorPanel.display(focused: ssh, store: rig.store).state
        #expect(rig.store.enabled)
        #expect(state != .off)
        #expect(MonitorPanel.failure(state, error: status.error) == "disk full")
        #expect(MonitorPanel.failure(.off, error: status.error) == nil)
        #expect(MonitorPanel.failure(state, error: nil) == nil)
    }

    @Test func aRefusedAgentActionStaysVisibleAndShowsNoCheckmark() async throws {
        let rig = MonitorRig()
        let stub = rig.stub
        stub.script { $0.saves = [{ throw AppError.Failed(message: "busy") }, {}] }
        let agent = MonitorDisplay.Agent(connection: "a", text: "absent", note: nil, actions: [.install], busy: false)
        let other = MonitorDisplay.Agent(connection: "b", text: "absent", note: nil, actions: [.install], busy: false)
        stub.script { $0.uninstall = { UninstallPrompt(title: "t", message: "m", action: "a") } }
        let status = PickStatus()
        let confirmer = AnsweringConfirmer(true)
        let refused = MonitorAgentRow.act(.install, connection: "a", store: rig.store, status: status, confirmer: confirmer)
        try #require(await finished(refused), "the refused install did not end")
        #expect(MonitorAgentRow.failure(agent, acted: "a", error: status.error) == "busy")
        #expect(MonitorAgentRow.failure(other, acted: "a", error: status.error) == nil)
        let started = MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: status, confirmer: confirmer)
        try #require(await finished(started), "the uninstall did not end")
        #expect(status.error == nil)
        #expect(MonitorAgentRow.failure(agent, acted: "a", error: status.error) == nil)
        #expect(stub.calls.filter { $0.contains("Agent") } == ["installAgent a", "uninstallAgent a"])
        for action in [MonitorDisplay.AgentAction.install, .uninstall] {
            let button = MonitorAgentRow.button(action) {}
            #expect(button.succeeded == 0, "\(action)")
            #expect(!button.showsSuccess, "\(action)")
        }
    }

    @Test func uninstallAsksFirst() async throws {
        let rig = MonitorRig()
        let stub = rig.stub
        let wording = UninstallPrompt(title: "Uninstall the agent?", message: "Kept sessions on web end.", action: "Uninstall")
        let status = PickStatus()
        let confirmer = AnsweringConfirmer(false)
        let none = MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: status, confirmer: confirmer)
        try #require(await finished(none), "the uninstall without wording did not end")
        #expect(confirmer.asked.isEmpty)
        stub.script { $0.uninstall = { wording } }
        let declined = MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: status, confirmer: confirmer)
        try #require(await finished(declined), "the declined uninstall did not end")
        #expect(confirmer.asked == [
            RokanKit.Confirmation(
                title: wording.title, message: wording.message, action: wording.action, cancel: L("ui-cancel"),
                identifier: "monitor-agent-uninstall"
            ),
        ])
        confirmer.answer = true
        let confirmed = MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: status, confirmer: confirmer)
        try #require(await finished(confirmed), "the confirmed uninstall did not end")
        #expect(stub.calls.filter { $0.contains("ninstall") } == [
            "uninstallConfirmation a", "uninstallConfirmation a", "uninstallConfirmation a", "uninstallAgent a",
        ])
        #expect(status.error == nil)
    }

    @Test(arguments: ["keep", "remove"]) func theUninstallOptionIsOffAtFirst(way: String) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let rig = MonitorRig()
        rig.stub.script { $0.uninstall = { UninstallPrompt(title: "t", message: "m", action: "a", openssh: OpensshOption(label: "l", note: "n")) } }
        let confirmer = DialogConfirmer(settings: s.fixture.model.settings) { s.frame }
        let task = MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: PickStatus(), confirmer: confirmer)
        try await s.fixture.waitUntil { AX.find("monitor-agent-uninstall-option", in: s.frame.attachedSheet) != nil }
        let sheet = try #require(s.frame.attachedSheet)
        #expect(AX.texts(in: sheet).contains("n"))
        if way == "remove" { AX.press(try #require(AX.find("monitor-agent-uninstall-option", in: sheet))) }
        AX.press(try #require(AX.find("monitor-agent-uninstall-confirm", in: sheet)))
        try #require(await finished(task), "the uninstall did not end")
        #expect(rig.stub.calls.last == (way == "keep" ? "uninstallAgent a" : "uninstallAgent a openssh"))
    }

    @Test(arguments: [false, true]) func aLockDropsTheUninstallThatStillFetchesItsQuestion(unlockedAgain: Bool) async throws {
        let password = "test-password"
        let fixture = try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let (rig, presenter, answer) = (MonitorRig(), AnsweringConfirmer(true), HeldResponse())
        let confirmer = UnlockedConfirmer(model: fixture.model, presenter: presenter)
        rig.stub.script {
            $0.uninstall = { await answer.waitIfHeld() ? UninstallPrompt(title: "t", message: "m", action: "a") : nil }
        }
        let uninstall = { MonitorAgentRow.act(.uninstall, connection: "a", store: rig.store, status: PickStatus(), confirmer: confirmer) }
        answer.hold()
        let held = uninstall()
        try await fixture.waitUntil { answer.waiting }
        fixture.lockUnseen(unlockWith: unlockedAgain ? password : nil)
        answer.release()
        try #require(await finished(held), "the uninstall did not end")
        #expect(presenter.asked.isEmpty && rig.stub.count("uninstallAgent") == 0)
        try #require(await finished(uninstall()), "the second uninstall did not end")
        #expect(presenter.asked.count == (unlockedAgain ? 1 : 0))
        #expect(rig.stub.count("uninstallAgent") == (unlockedAgain ? 1 : 0))
    }

    @Test func aLevelHintSaysAMinuteOnlyForTheAlarm() {
        let hint = { MonitorPanel.levelHelp(.init(text: "", level: $0, fraction: nil, alarm: $1)) }
        #expect(hint(.normal, .normal) == nil)
        #expect(hint(.high, .normal) == L("ui-tip-bar-high"))
        #expect(hint(.alert, .high) == L("ui-tip-bar-alert"))
        #expect(hint(.alert, .alert) == L("ui-tip-level-alert"))
    }

    @Test func theSparklineHeadingTakesTheLevelOfItsNumber() throws {
        var hot = host("c", seq: 1, cpu: 950)
        (hot.usage.cpuReadingLevel, hot.usage.memoryReadingLevel) = (.alert, .alert)
        let live = try live(hot)
        #expect(LiveMonitor.headingLevel("cpu", .line, live) == .alert)
        #expect(LiveMonitor.headingLevel("cpu", .bar, live) == .normal)
        #expect(LiveMonitor.headingLevel("memory", .line, live) == .normal)
    }

    @Test(arguments: ["load", "latency"]) func thePanelAndItsPreviewNameAMissingReading(id: String) async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let live = try live(host("c", seq: 1))
        for compact in [false, true] {
            for style in WidgetEditor.styles.map(\.style) {
                let reading = WidgetReading(widget: MonitorWidget(id: id, style: style), live: live, compact: compact)
                scene.hosting.rootView = AnyView(reading.id("\(compact) \(style)").frame(width: 288)
                    .environment(scene.fixture.model).environment(scene.settings).environment(scene.window).environment(MonitorRig().store)
                    .environment(scene.stores.processes).environment(scene.stores.forwards))
                try await scene.until { AX.texts(in: scene.frame).contains(missingWidget(id: id)) }
                #expect(!AX.texts(in: scene.frame).contains(widgetTitle(id: id)))
            }
        }
    }

    @Test func agentInstallationStatesShowWhatTheyNeed() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        for (state, action) in [(MonitorAgentState.absent, "ui-manage-install"), (.denied, "monitor-agent-authorize"),
                                (.stopped, "monitor-agent-reinstall"), (.installing, "")] {
            let model = MonitorAgent(state: state, text: "Status", detail: "Runs as administrator", note: "", failed: false, others: 0)
            scene.hosting.rootView = AnyView(MonitorAgentRow(agent: MonitorDisplay.agent("host", model), error: nil) { _ in }
                .frame(width: 288).environment(scene.window).environment(scene.settings))
            try await scene.until {
                guard AX.texts(in: scene.frame).contains("Runs as administrator") else { return false }
                if action.isEmpty { return AX.find("monitor-agent-busy", in: scene.frame) != nil }
                guard let button = AX.find("monitor-agent-install", in: scene.frame) else { return false }
                return AX.name(button) == L(action)
            }
            if state == .absent {
                let root = try #require(AX.frame("monitor-agent-detail-line", in: scene.frame))
                let button = try #require(AX.frame("monitor-agent-install", in: scene.frame))
                #expect(root.maxX < button.minX)
                #expect(abs(root.midY - button.midY) <= 1)
            }
        }
    }

    @Test func uninstallHighlightsOtherAccounts() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let host = Fixture.Showcase.hosts[11]
        stores.sessions.connect(connection: host)
        stores.monitor.claim(UUID().uuidString, connection: host)
        try await fixture.waitUntil(seconds: 8) { stores.monitor.agent(connection: host)?.state == .running }
        let question = try #require(await stores.monitor.uninstallConfirmation(connection: host))
        let lines = question.message.components(separatedBy: "\n")
        try #require(lines.count == 2)
        #expect(lines[1] == L("agent-uninstall-sites", ["sites": "3", "certs": "1"]))
        let confirmer = AnsweringConfirmer(false)
        await MonitorAgentRow.act(.uninstall, connection: host, store: stores.monitor, status: PickStatus(), confirmer: confirmer).value
        let dialog = try #require(confirmer.asked.first)
        #expect(dialog.warning?.contains("2") == true)
        #expect(dialog.warning == question.warning)
        #expect(dialog.message == question.message)
        #expect(stores.monitor.agent(connection: host)?.text.contains("0.1.0") == true)
    }

    @Test func agentActionsStayAtTheBottomDuringRecovery() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = try await Scene.make()
        defer { scene.close() }
        var reading = host(Scene.a, seq: 5)
        reading.agent = MonitorAgent(state: .absent, text: "Install", detail: nil, note: "", failed: false, others: 0)
        scene.rig.stub.script { $0.hosts = [reading] }
        scene.rig.notify()
        try await scene.until { AX.find("monitor-agent-install", in: scene.frame) != nil }
        let button = try #require(AX.frame("monitor-agent-install", in: scene.frame))
        #expect(scene.frame.convertFromScreen(button).minY >= 0)
        reading.usage.status = .paused
        reading.text.status = "Paused"
        scene.rig.stub.script { $0.hosts = [reading] }
        scene.rig.notify()
        try await scene.until { AX.find("monitor-status", in: scene.frame) != nil }
        #expect(AX.frame("monitor-agent-install", in: scene.frame)?.minY == button.minY)
    }

    @Test func macWithoutAgentShowsInstall() async throws {
        let scene = try await ShellScene.make(page: .terminal)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let stores = scene.stores
        let host = Fixture.Showcase.hosts[12]
        stores.sessions.connect(connection: host)
        try await scene.fixture.waitUntil(seconds: 8) { stores.monitor.agent(connection: host)?.state == .absent }
        let tabs = scene.panels(.terminal).filter { $0.dock == .trailing }.map(\.id)
        #expect(tabs == ["monitor", "processes", "system", "commands"])
        for (panel, title) in [("monitor", "monitor-status-needs-agent"), ("processes", "processes-status-needs-agent")] {
            AX.press(try #require(AX.find("dock-tab-\(panel)", in: scene.frame)))
            try await scene.fixture.waitUntil(seconds: 8) {
                scene.hosting.layoutSubtreeIfNeeded()
                return AX.texts(in: scene.frame).contains(L(title))
            }
            #expect(AX.texts(in: scene.frame).contains(L("monitor-needs-agent-detail")))
            let install = try #require(AX.find("monitor-agent-install", in: scene.frame))
            #expect(AX.name(install) == L("ui-manage-install"))
        }
    }

    @Test func windowsWithoutAgentSaysItOnce() async throws {
        let scene = try await ShellScene.make(page: .terminal)
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let stores = scene.stores
        _ = await scene.fixture.app.mockDesktops(scene: .states)
        let host = try #require(stores.hosts.commandTargets().first { $0.name == "pc-no-agent" }?.id)
        stores.sessions.connect(connection: host)
        try await scene.fixture.waitUntil(seconds: 8) { stores.monitor.agent(connection: host)?.state == .absent }
        for panel in ["monitor", "processes"] {
            AX.press(try #require(AX.find("dock-tab-\(panel)", in: scene.frame)))
            try await scene.fixture.waitUntil(seconds: 8) {
                scene.hosting.layoutSubtreeIfNeeded()
                return AX.texts(in: scene.frame).filter { $0 == L("win-agent-absent") }.count == 1
                    && AX.texts(in: scene.frame).contains(L("win-agent-root-note"))
            }
            #expect(!AX.texts(in: scene.frame).contains(L("monitor-needs-agent-detail")))
            #expect(AX.find("monitor-agent-install", in: scene.frame) != nil)
        }
    }

    @Test func theAgentRowStacksInANarrowDock() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let narrow: CGFloat = 132
        func size(_ view: some View, width: CGFloat) -> CGSize {
            NSHostingController(rootView: view.environment(settings))
                .sizeThatFits(in: CGSize(width: width, height: 10_000))
        }
        for density in [Density.compact, .standard] {
            try await settings.setDensity(density)
            let theme = settings.theme
            let body = Font(theme.font(.small))
            func wrapped(_ text: String) -> CGFloat {
                size(Text(verbatim: text).font(body).fixedSize(horizontal: false, vertical: true), width: narrow).height
            }
            let text = "The agent is not running."
            let note = "An error occurred while updating the agent on this host."
            let error = "The agent cannot be changed right now."
            let both = MonitorDisplay.Agent(
                connection: "c", text: text, note: note, actions: [.install, .uninstall], busy: false
            )
            let button = size(
                MonitorAgentRow.button(.uninstall) {}.buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)), width: 600
            )
            let tight = size(MonitorAgentRow(agent: both, error: error) { _ in }, width: narrow)
            #expect(tight.width <= narrow, "\(density) agent row: \(tight.width) pt")
            let stacked = wrapped(text) + wrapped(note) + wrapped(error) + button.height
            #expect(tight.height >= stacked - 0.5, "\(density) agent row: \(tight.height) pt, stacked \(stacked) pt")

            let stopped = MonitorDisplay.Agent(
                connection: "c", text: text, detail: "Runs as root.", note: nil, actions: [.reinstall], busy: false
            )
            let wide = size(MonitorAgentRow(agent: stopped, error: nil) { _ in }, width: 600)
            #expect(wide.width <= 600)
            #expect(wide.height >= wrapped(text) + button.height, "\(density) wide: \(wide.height) pt")
        }
    }

    @Test func leavingThePanelReleasesItsFollow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.mounts.panels = []
        try await s.until { s.mounts.disappeared == 1 && s.store.connection == nil }
        #expect(s.store.points == [])
    }

    @Test func aReplacedPanelKeepsTheFollow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.mounts.panels = [0, 1]
        try await s.until { s.mounts.appeared == 2 }
        s.mounts.panels = [1]
        try await s.until { s.mounts.disappeared == 1 }
        #expect(s.store.connection == Scene.a)
        #expect(s.store.points == [point(1_000)])
        #expect(s.rig.stub.count("detail initial") == 1)
        s.mounts.panels = []
        try await s.until { s.store.connection == nil }
    }
}
