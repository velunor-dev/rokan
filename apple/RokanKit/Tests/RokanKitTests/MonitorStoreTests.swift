// Tests monitor subscriptions, history cursors and agent actions. Mock integration waits span real sampling
// ticks. MonitorRig controls delivery for deterministic store tests (see MonitorStub.swift).
import Foundation
import Observation
import os
import RokanCore
@testable import RokanKit
import Testing

@MainActor struct MonitorStoreTests {
    @Test func aFollowedHostGetsItsValuesAndPoints() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let connection = Fixture.Showcase.hosts[0]
        stores.sessions.connect(connection: connection)
        let monitor = stores.monitor
        monitor.claim(UUID().uuidString, connection: connection)
        try await fixture.waitUntil(seconds: 8) { monitor.host?.text.memory.isEmpty == false && monitor.points.count > 1 }
        #expect(monitor.host?.usage.connection == connection)
        let times = monitor.points.map(\.at)
        #expect(zip(times, times.dropFirst()).allSatisfy { $0 < $1 })
    }

    @Test func seedingTheRealMockAppFillsUsage() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let first = Set((0..<3).compactMap { stores.hosts.row(at: $0)?.id })
        #expect(first.count == 3)
        #expect(fixture.app.mockMonitorHosts(count: 3) == 3)
        let monitor = stores.monitor
        try await fixture.waitUntil(seconds: 8) {
            Set(monitor.usage.keys) == first && monitor.usage.values.contains { !$0.cpuText.isEmpty }
        }
        #expect(monitor.usage.count == 3)
        #expect(stores.sessions.snapshot.sessions.isEmpty)
    }

    @Test func aSettingsNoticeRefreshesThePreferences() {
        let rig = MonitorRig()
        rig.stub.script {
            $0.state = MonitorSnapshot(enabled: false, cpuLimit: 80, memoryLimit: 70, diskLimit: 60, hosts: [], alerts: [])
        }
        rig.notify(.settings)
        #expect(!rig.store.enabled)
        #expect(rig.store.limits == MonitorLimits(cpu: 80, memory: 70, disk: 60))
    }

    @Test func monitorVersionsInvalidateObservedReads() {
        let rig = MonitorRig()
        let changes = OSAllocatedUnfairLock(initialState: 0)
        let reads: [() -> Void] = [
            { _ = rig.store.info(connection: "a") },
            { _ = rig.store.infoAt(connection: "a") },
            { _ = rig.store.agent(connection: "a") },
            { _ = rig.store.availableSpace(connection: "a", directory: "/") },
        ]
        for read in reads {
            withObservationTracking { read() } onChange: { changes.withLock { $0 += 1 } }
        }
        rig.notify()
        #expect(changes.withLock { $0 } == 0)
        rig.stub.script { $0.infoVersion += 1; $0.agentVersion += 1; $0.spaceVersion += 1 }
        rig.notify()
        #expect(changes.withLock { $0 } == reads.count)
    }

    @Test func unchangedPreferencesAreNotReassigned() {
        let rig = MonitorRig()
        let alert = MonitorAlert(id: "disk-1", serial: 1, connection: "c", title: "web", body: "/data")
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking {
            _ = rig.store.enabled
            _ = rig.store.limits
        } onChange: {
            changes.withLock { $0 += 1 }
        }
        rig.stub.script { $0.state.alerts = [alert] }
        rig.notify()
        #expect(rig.store.alerts == [alert])
        #expect(changes.withLock { $0 } == 0)
    }

    @Test func usageIsKeyedByConnectionAndAssignedOnlyWhenChanged() {
        let rig = MonitorRig()
        let (a, b) = (usage("a", cpu: 230, cpuText: "23%"), usage("b", load: "0.92"))
        rig.stub.script { $0.state.hosts = [a, b] }
        rig.notify()
        #expect(rig.store.usage == ["a": a, "b": b])
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = rig.store.usage } onChange: { changes.withLock { $0 += 1 } }
        rig.notify()
        #expect(changes.withLock { $0 } == 0)
        rig.stub.script { $0.state.hosts = [a] }
        rig.notify()
        #expect(changes.withLock { $0 } == 1)
        #expect(rig.store.usage == ["a": a])
    }

    @Test func aHostsReadingChangesOnlyWithThatHost() {
        let rig = MonitorRig()
        let a = usage("a", cpu: 230, cpuText: "23%")
        rig.stub.script { $0.state.hosts = [a, usage("b", load: "0.92")] }
        rig.notify()
        let reading = rig.store.reading("a")
        #expect(reading.usage == a)
        let changes = OSAllocatedUnfairLock(initialState: 0)
        let track = {
            withObservationTracking { _ = reading.usage } onChange: { changes.withLock { $0 += 1 } }
        }
        track()
        rig.stub.script { $0.state.hosts = [a, usage("b", load: "1.10")] }
        rig.notify()
        #expect(rig.store.usage["b"]?.loadText == "1.10")
        #expect(changes.withLock { $0 } == 0)
        let busier = usage("a", cpu: 410, cpuText: "41%")
        rig.stub.script { $0.state.hosts = [busier] }
        rig.notify()
        #expect(changes.withLock { $0 } == 1)
        #expect(reading.usage == busier)
        track()
        rig.stub.script { $0.state.hosts = [] }
        rig.notify()
        #expect(changes.withLock { $0 } == 2)
        #expect(reading.usage == nil)
        #expect(rig.store.reading("a") === reading)
    }

    @Test func aResetReplacesTheFullUsageSnapshotBeforeApplyingChanges() {
        let rig = MonitorRig()
        let rows = (0...200).map { usage(String($0)) }
        rig.stub.script {
            $0.state.hosts = rows
        }
        rig.notify()
        #expect(rig.stub.calls == ["summary", "usageSince"])
        #expect(rig.store.usage.count == rows.count)
        let changed = usage("0", cpu: 230)
        rig.stub.forget()
        rig.stub.script {
            $0.state.hosts[0] = changed
            $0.state.hosts.removeLast()
            $0.usageDelta = UsageDelta(version: 2, reset: false, changed: [changed], removed: ["200"])
        }
        rig.notify()
        #expect(rig.stub.calls == ["summary", "usageSince"])
        #expect(rig.store.usage["0"] == changed)
        #expect(rig.store.reading("200").usage == nil)
        #expect(rig.store.usage.count == 200)
    }

    @Test func idlePinDoesNotRequestUsageOrDetail() {
        let rig = MonitorRig()
        rig.stub.script { $0.state.hosts = [usage("a")] }
        let initial = rig.stub.summary()
        let bridge = ManualBridge()
        rig.stub.forget()
        let store = MonitorStore(monitor: rig.stub, bridge: bridge.bridge, slot: .pin, initial: initial)
        #expect(rig.stub.count("summary") == 0)
        rig.stub.forget()
        bridge.notify(.monitor)
        bridge.notify(.settings)
        #expect(rig.stub.calls.isEmpty)
        store.claim("pin", connection: "a")
        #expect(store.connection == "a" && rig.stub.count("summary") == 1)
        #expect(!rig.stub.calls.contains { $0.hasPrefix("usage") })
        store.release("pin")
        rig.stub.forget()
        store.refresh()
        #expect(rig.stub.calls.isEmpty)
    }

    @Test func anUnfollowedStoreReadsOnlyTheSnapshot() {
        let rig = MonitorRig()
        rig.stub.script { $0.hosts = [host("c", seq: 3)] }
        rig.notify()
        #expect(rig.stub.calls == ["summary"])
    }

    @Test func aFollowedStoreSeedsFromTheHistoryThenAppends() {
        let rig = MonitorRig()
        rig.seed(seq: 5, points: [point(1), point(2)])
        #expect(rig.stub.count("detail initial") == 1)
        #expect(rig.store.connection == "c")
        #expect(rig.store.host?.seq == 5)
        rig.step(seq: 6, points: [point(3)])
        #expect(rig.stub.count("detail 5") == 1)
        #expect(rig.store.points == [point(1), point(2), point(3)])
        #expect(rig.store.host?.seq == 6)
        rig.stub.script { $0.dropFront = 2 }
        rig.step(seq: 7, points: [point(4)])
        #expect(rig.store.points == [point(3), point(4)])
        #expect(rig.stub.count("detail 6") == 1)
        #expect(rig.stub.count("detail initial") == 1)
    }

    @Test func anUnchangedHostFetchesNoHistory() {
        let rig = MonitorRig()
        rig.seed(seq: 5, points: [point(1)])
        rig.stub.forget()
        rig.notify()
        #expect(rig.stub.calls == ["summary", "detail 5"])
        rig.stub.script { $0.hosts = [host("c", seq: 5, cpu: 420)] }
        rig.notify()
        #expect(rig.stub.calls == ["summary", "detail 5", "summary", "detail 5"])
        #expect(rig.store.host?.usage.cpu == 420)
        #expect(rig.store.points == [point(1)])
    }

    @Test func anEmptyAnswerStillMovesTheCursor() {
        let rig = MonitorRig()
        rig.seed(seq: 5, points: [point(1)])
        rig.step(seq: 6, points: [])
        #expect(rig.store.points == [point(1)])
        rig.step(seq: 7, points: [point(2)])
        #expect(rig.stub.count("detail 6") == 1)
        #expect(rig.store.points == [point(1), point(2)])
    }

    @Test func aResetReplacesThePointsEvenWhenEmpty() {
        let rig = MonitorRig()
        rig.seed(seq: 5, points: [point(1), point(2)])
        rig.step(seq: 6, points: [], reset: true)
        #expect(rig.store.points == [])
        rig.step(seq: 7, points: [point(9)], reset: true)
        #expect(rig.store.points == [point(9)])
    }

    @Test func aSwitchNeverPairsTheNewConnectionWithTheOldHost() {
        let rig = MonitorRig()
        rig.seed("a", seq: 5, points: [point(1), point(2)])
        rig.stub.script {
            $0.hosts = [host("b", seq: 3)]
            $0.histories = [MonitorHistory(points: [point(7)], cursor: 3)]
        }
        let store = rig.store
        let reads = OSAllocatedUnfairLock<[(connection: String?, host: String?, empty: Bool)]>(initialState: [])
        let read: @Sendable () -> Void = {
            MainActor.assumeIsolated {
                let seen = (store.connection, store.host?.usage.connection, store.points.isEmpty)
                reads.withLock { $0.append(seen) }
            }
        }
        withObservationTracking { _ = store.connection } onChange: { read() }
        withObservationTracking { _ = store.host } onChange: { read() }
        withObservationTracking { _ = store.points } onChange: { read() }
        store.follow("b", by: rig.owner)
        let seen = reads.withLock { $0 }
        #expect(seen.count == 3)
        #expect(!seen.contains { $0.connection == "b" && ($0.host == "a" || !$0.empty) })
        #expect(store.connection == "b")
        #expect(store.host?.usage.connection == "b")
        #expect(store.points == [point(7)])
    }

    @Test func aDisabledStoreReadsNoDetails() {
        let rig = MonitorRig()
        rig.seed(seq: 5, points: [point(1)])
        rig.stub.script { $0.state.enabled = false }
        rig.notify()
        #expect(!rig.store.enabled)
        #expect(rig.store.host == nil)
        #expect(rig.store.points == [])
        rig.stub.forget()
        rig.notify()
        rig.notify()
        #expect(rig.stub.calls == ["summary", "summary"])
        #expect(rig.store.connection == "c")
    }

    @Test func remoteNetworkHistoryIsOnTheScaleOfTheLiveTraffic() throws {
        let rig = MonitorRig()
        let live = point(180_000, rx: 1_200_000, tx: 340_000)
        rig.seed(seq: 180, points: [live])
        rig.store.seedChartHistory()
        let history = rig.store.points
        #expect(history.last == live)
        for rate in [\MonitorPoint.rx, \.tx] {
            let current = Double(try #require(live[keyPath: rate]))
            let values = history.compactMap { $0[keyPath: rate] }.map { Double($0) }
            #expect(values.count == 180)
            let earlierPeak = try #require(values.dropLast(48).max())
            #expect(earlierPeak > current / 2)
            let changes = zip(values, values.dropFirst()).map { abs($1 - $0) }
            let largestStep = try #require(changes.dropLast(48).max())
            #expect(changes.suffix(48).allSatisfy { $0 <= largestStep })
        }
        let sudden = point(181_000, rx: 0, tx: 0)
        rig.step(seq: 181, points: [sudden])
        #expect(rig.store.points.suffix(2) == [live, sudden])
    }

    @Test func seededHistoryMeetsTheLiveSampleAtOneSecondIntervals() throws {
        let rig = MonitorRig()
        var live = point(180_000, rx: 130_000, tx: 10_000, read: 264_000, written: 520_000)
        live.cpu = 390
        live.gpu = 70
        rig.seed(seq: 180, points: [live])
        rig.store.seedChartHistory()
        let points = rig.store.points
        #expect(points.count == 180)
        #expect(points.last == live)
        #expect(zip(points, points.dropFirst()).allSatisfy { $0.at + 1000 == $1.at })
        let before = try #require(points.dropLast().last)
        #expect(abs(Int(try #require(before.cpu)) - 390) <= 3)
        #expect(abs(Int(try #require(before.gpu)) - 70) <= 3)
        for rate in [\MonitorPoint.rx, \.tx, \.read, \.written] {
            let delta = Double(try #require(before[keyPath: rate])) - Double(try #require(live[keyPath: rate]))
            #expect(abs(delta) < Double(try #require(points.compactMap { $0[keyPath: rate] }.max())) * 0.01)
        }
    }

    @Test func agentActionsGoToTheConnectionTheyWereGiven() async throws {
        let rig = MonitorRig()
        rig.seed("a", seq: 5, points: [point(1)])
        let (held, release) = AsyncStream<Void>.makeStream()
        defer { release.finish() }
        let entered = OSAllocatedUnfairLock(initialState: false)
        rig.stub.script {
            $0.saves = [{
                entered.withLock { $0 = true }
                for await _ in held { return }
            }, {}]
        }
        let store = rig.store
        let install = Task { try await store.installAgent(connection: "a") }
        try #require(await eventually { entered.withLock { $0 } }, "the install never reached the model")
        rig.stub.script {
            $0.hosts = [host("b", seq: 3)]
            $0.histories = [MonitorHistory(points: [], cursor: 3)]
        }
        store.follow("b", by: rig.owner)
        release.yield()
        try #require(await finished(install), "the install did not end")
        try await install.value
        try await store.uninstallAgent(connection: "a", removeOpenssh: false)
        #expect(store.connection == "b")
        #expect(rig.stub.calls.filter { $0.contains("Agent") } == ["installAgent a", "uninstallAgent a"])
    }
}
