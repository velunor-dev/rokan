import RokanCore
import RokanKit
import Testing

@MainActor struct TrayStoreTests {
    @Test func refreshReadsTheTraySnapshot() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let silent = TrayStore(tray: fixture.app.tray(), bridge: Bridge())
        let id = stores.sessions.openLocal()
        silent.refresh()
        #expect(silent.snapshot.sessions.map(\.id) == [id])
        try await fixture.waitUntil { stores.tray.snapshot == fixture.app.tray().state() }
        stores.sessions.closeSession(session: id)
        try await fixture.waitUntil { !stores.tray.snapshot.busy }
    }

    @Test func activeTransfersHaveSpeedAndDisappearOnLock() async throws {
        let scene = try await ShellScene.make(scenario: .overview)
        defer { scene.close() }
        let fixture = scene.fixture
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        try #require(await fixture.app.mockOverview())
        let tray = scene.stores.tray
        try await fixture.waitUntil {
            tray.snapshot.transfers.count == 2 && scene.stores.transfers.allRows.filter { Set($0.rates.compactMap(\.self)).count > 1 }.count == 2
        }
        #expect(tray.snapshot.transfers.allSatisfy { !$0.name.isEmpty && $0.percent != nil && !$0.speed.isEmpty })
        let rows = scene.stores.transfers.allRows.filter { $0.state == .running }
        #expect(rows.count == 2)
        fixture.lockUnseen()
        tray.refresh()
        #expect(tray.snapshot.transfers.isEmpty)
    }

    @Test func lockedSnapshotHasNoNames() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        let id = stores.sessions.connect(connection: try await fixture.firstConnectionID)
        try await fixture.waitUntil { stores.tray.snapshot.sessions.first?.id == id }
        fixture.lockUnseen()
        stores.tray.refresh()
        let state = stores.tray.snapshot
        #expect(state.icon == .locked)
        #expect(state.sessions.isEmpty && state.forwards.isEmpty && state.transfersSummary.isEmpty)
        #expect(state.counts.ssh == 1 && state.busy)
        #expect(state.quitSummary == "Currently running: 1 connection. Quitting Rokan will end this activity.")
    }
}
