import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct BatchTests {
    @Test func confirmationFreezesOfflineTargetsAndCommand() async throws {
        let scene = try await ShellScene.make()
        defer { scene.close() }
        let hosts = scene.stores.hosts
        let model = scene.fixture.model
        let batch = scene.window.batch
        let ids = hosts.commandTargets().filter { !$0.connected }.prefix(2).map(\.id)
        try #require(ids.count == 2)
        batch.active = true
        batch.toggle(ids)
        batch.command = "uptime"
        batch.confirm(model.batches)
        let request = try #require(batch.request)
        batch.toggle(ids)
        #expect(batch.checked.isEmpty)
        #expect(model.batchRuns.isEmpty)
        batch.execute(request, app: model, window: scene.window, settings: scene.settings)
        batch.execute(request, app: model, window: scene.window, settings: scene.settings)
        try await scene.until { scene.settings.layout(page: "overview")?.bottom.active == "batch-results" }
        #expect(model.batchRuns.count == 1)
        let run = try #require(model.batchRuns.first)
        #expect(run.rows.map(\.target.id) == ids)
        #expect(run.command == "uptime")
    }

    @Test func theBarShowsUpToFourLinesOfACommand() async throws {
        let scene = try await ShellScene.make()
        defer { scene.close() }
        let batch = scene.window.batch
        batch.active = true
        let bar = NSHostingView(
            rootView: BatchBar().environment(scene.fixture.model).environment(scene.window).environment(scene.settings)
        )
        func field(in view: NSView) -> NSTextField? {
            view as? FocusingField ?? view.subviews.lazy.compactMap(field).first
        }
        let sizes = try ["uptime", "1\r\n2\r\n3", "1\n2\n3\n4", "1\n2\n3\n4\n5\n6"].map { command in
            batch.command = command
            bar.rootView = BatchBar().environment(scene.fixture.model).environment(scene.window).environment(scene.settings)
            bar.layoutSubtreeIfNeeded()
            bar.frame = NSRect(origin: .zero, size: .init(width: 800, height: bar.fittingSize.height))
            bar.layoutSubtreeIfNeeded()
            let text = try #require(field(in: bar))
            return [bar.frame.height, text.frame.height, text.intrinsicContentSize.height]
        }
        let (height, line) = (CGFloat(scene.settings.theme.metrics.h40), sizes[0][2])
        #expect(sizes == [(1, 1), (3, 3), (4, 4), (4, 6)].map { [height + line * ($0 - 1), line * $0, line * $1] })
    }

    @Test func showcaseHasRunningFailedAndSuccessfulResults() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = try await ShellScene.make()
        defer { scene.close() }
        let model = scene.fixture.model
        let connected = [Fixture.Showcase.hosts[0], Fixture.Showcase.hosts[2]]
        for id in connected { scene.stores.sessions.connect(connection: id) }
        try await scene.until {
            let online = scene.stores.hosts.commandTargets().filter(\.connected).map(\.id)
            return Set(online).isSuperset(of: connected)
        }
        scene.frame.setContentSize(.init(width: 1440, height: 600))
        await scene.window.showBatchResults(app: model, hosts: scene.stores.hosts)
        try await scene.until {
            model.batchRuns.first?.rows.contains { $0.exitCode == 100 } == true &&
                scene.settings.layout(page: "overview")?.bottom.active == "batch-results"
        }
        try await scene.until { AX.find("batch-copy-\(connected[1])", in: scene.frame) != nil }
        try await scene.until {
            guard let footer = AX.frame("batch-show-\(connected[1])", in: scene.frame),
                  let bar = AX.frame("batch-run", in: scene.frame) else { return false }
            return footer.minY > bar.maxY
        }
        #expect(AX.find("dock-bottom-collapse", in: scene.frame) != nil)
        #expect(AX.find("dock-tab-batch-results", in: scene.frame) == nil)
        let run = try #require(model.batchRuns.first)
        #expect(run.rows.count == 3)
        #expect(run.rows.contains { $0.exitCode == 0 })
        let running = try #require(run.rows.first { $0.status == .running })
        model.batches.stop(run: run.id, host: running.target.id)
        try await scene.until { model.batchRuns.first?.rows.contains { $0.status == .stopped } == true }
    }
}
