import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct SystemPanelTests {
    @Test func showcaseHasLocalReadingsAndCachedRemoteConfiguration() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let monitor = stores.monitor
        let local = monitor.localId
        let remote = Fixture.Showcase.hosts[0]
        let owner = UUID().uuidString
        defer { monitor.release(owner) }
        stores.sessions.openLocal()
        monitor.watchLocal(visible: true)
        monitor.claim(owner, connection: local)
        try await fixture.waitUntil(seconds: 10) {
            monitor.host?.gpus.first?.vramText.isEmpty == false && monitor.points.last?.gpu != nil && monitor.infoAt(connection: local) != nil
        }
        #expect(monitor.usage[local] == nil)
        let localCPU = monitor.info(connection: local).filter { $0.group == .cpu }
        #expect(localCPU.map(\.value) == ["Apple M3 Pro", "12 · 6 performance + 6 efficiency", "ARMv8.6"])
        let session = stores.sessions.connect(connection: remote)
        monitor.follow(remote, by: owner)
        try await fixture.waitUntil(seconds: 10) { monitor.host?.gpus.count == 2 && monitor.infoAt(connection: remote) != nil }
        let info = monitor.info(connection: remote)
        let cpu = info.filter { $0.group == .cpu }
        #expect(cpu.map(\.value) == ["AMD EPYC 7543", "4 physical · 4 logical", "2800 MHz", "AES-NI · AMD-V"])
        let drives = info.filter { $0.group == .disk }
        #expect(drives.map(\.label) == ["nvme0n1"])
        #expect(drives.first?.value == "512 GB · SSD")
        #expect(drives.first?.model == "Samsung SSD 980")
        let cards = info.filter { $0.group == .gpu }
        #expect(cards.count == 2)
        #expect(cards.allSatisfy { $0.label.contains("NVIDIA") && $0.value.contains("GB") })
        #expect(monitor.localUsage != nil)
        try await monitor.refreshInfo(connection: remote)
        let at = try #require(monitor.infoAt(connection: remote))
        stores.sessions.closeSession(session: session)
        try await fixture.waitUntil { monitor.usage[remote] == nil }
        #expect(monitor.infoAt(connection: remote) == at)
        #expect(monitor.info(connection: remote) == info)
    }

    @Test func configGroupListsInfoLines() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let id = Fixture.Showcase.hosts[0]
        let rig = MonitorRig()
        var reading = host(id, seq: 1)
        reading.agent = MonitorAgent(state: .running, text: "Running · 1.0", detail: nil, note: "Launch", failed: false, others: 0)
        rig.stub.script {
            $0.hosts = [reading]
            $0.info = [
                InfoLine(group: .cpu, label: L("monitor-info-model"), value: "M3"),
                InfoLine(group: .memory, label: "Total", value: "8 GB"),
                InfoLine(group: .system, label: "OS", value: "macOS"),
            ]
        }
        stores.sessions.connect(connection: id)
        let root = SystemPanel().environment(stores.sessions).environment(stores.hosts)
            .environment(fixture.model).environment(rig.store).environment(fixture.model.settings).environment(WindowState())
        let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 360, height: 780), styleMask: [.titled], backing: .buffered, defer: false)
        frame.isReleasedWhenClosed = false
        defer { fixture.close(frame) }
        frame.contentView = NSHostingView(rootView: root)
        try await fixture.waitUntil {
            frame.contentView?.layoutSubtreeIfNeeded()
            return AX.find("system-config-refresh", in: frame) != nil
        }
        for group in ["cpu", "memory", "system"] {
            #expect(AX.find("system-config-\(group)", in: frame) != nil)
        }
        #expect(AX.find("system-config-gpu", in: frame) == nil)
        #expect(AX.find("system-config-disk", in: frame) == nil)
        let uninstall = try #require(AX.find("monitor-agent-uninstall", in: frame))
        #expect(AX.name(uninstall) == L("monitor-agent-uninstall-action"))
        #expect(AX.texts(in: frame).contains("Running · 1.0"))
        #expect(AX.texts(in: frame).contains("Launch"))
        reading.agent = MonitorAgent(state: .removing, text: "Removing…", detail: nil, note: "", failed: false, others: 0)
        rig.stub.script {
            $0.hosts = [reading]
            $0.agentVersion += 1
        }
        rig.notify()
        try await fixture.waitUntil { AX.texts(in: frame).contains("Removing…") }
        #expect(AX.find("monitor-agent-uninstall", in: frame) == nil)
        reading.agent = MonitorAgent(state: .running, text: "Outdated", detail: nil, note: "", failed: true, others: 0)
        rig.stub.script {
            $0.hosts = [reading]
            $0.agentVersion += 1
        }
        rig.notify()
        try await fixture.waitUntil { AX.find("monitor-agent-text", in: frame) == nil }
        AX.press(try #require(AX.find("system-config-refresh", in: frame)))
        try await fixture.waitUntil { rig.stub.count("refreshInfo \(id)") == 1 }
        stores.sessions.openLocal()
        try await fixture.waitUntil { AX.find("system-shell", in: frame) != nil }
        #expect(AX.find("monitor-agent-text", in: frame) == nil)
    }
}
