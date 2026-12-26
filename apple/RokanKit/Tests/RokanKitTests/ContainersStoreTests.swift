import os
import RokanCore
@testable import RokanKit
import Testing

private final class CountingContainers: Containers, @unchecked Sendable {
    let counts = OSAllocatedUnfairLock(initialState: (headers: 0, versions: 0, deltas: 0, bytes: 0, revision: UInt64(0)))

    override func state() -> ContainersSnapshot {
        let snapshot = super.state()
        counts.withLock {
            $0.headers += 1
            $0.revision = snapshot.revision
        }
        return snapshot
    }

    override func versions() -> ContainerVersions {
        let header = counts.withLock { ContainerVersions(revision: $0.revision, pullVersion: UInt64($0.versions + 1)) }
        var buffer: [UInt8] = []
        FfiConverterTypeContainerVersions.write(header, into: &buffer)
        let bytes = buffer.count
        counts.withLock {
            $0.versions += 1
            $0.bytes += bytes
        }
        return header
    }

    override func pullDelta(version: UInt64, after: UInt64) -> PullDelta {
        let layer = PullLayer(id: "000000000000", status: "Downloading", current: version + 1, total: 12)
        let initial = version == 0
        let data = PullState(summary: "Downloading 2 / 12", image: "alpine", running: true,
                             layers: initial ? Array(repeating: layer, count: 1024) : [layer],
                             other: initial ? Array(repeating: "old", count: 500) : ["added"], ended: nil, success: false, failure: nil)
        let delta = PullDelta(version: version + 1, next: after + (initial ? 500 : 1), reset: initial,
                              indices: initial ? [] : [0], dropFront: initial ? 0 : 1, data: data)
        var buffer: [UInt8] = []
        FfiConverterTypePullDelta.write(delta, into: &buffer)
        let bytes = buffer.count
        counts.withLock {
            $0.deltas += 1
            $0.bytes += bytes
        }
        return delta
    }
}

@MainActor @Suite(.serialized) struct ContainersStoreTests {
    @Test func progressOnlyReadsVersionsAndOneLayer() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let model = CountingContainers(unsafeFromHandle: fixture.app.containers().uniffiCloneHandle())
        let store = ContainersStore(containers: model, bridge: fixture.bridge)
        let before = model.counts.withLock { $0 }
        store.refresh()
        let after = model.counts.withLock { $0 }
        #expect(after.headers == before.headers)
        #expect(after.versions == before.versions + 1 && after.deltas == before.deltas + 1)
        #expect(after.bytes - before.bytes == 147)
        #expect(store.pull.layers.count == 1024 && store.pull.layers[0].current == 2)
        #expect(store.pull.other.count == 500 && store.pull.other.last == "added")
    }

    @Test func disclosureClearsOnSelectionAndHide() async throws {
        let (fixture, stores) = try await Fixture.watchingContainers()
        defer { fixture.model.shutdown() }
        let store = stores.containers
        try await fixture.waitUntil { store.snapshot.details != nil }
        store.console = .environment
        store.toggleEnv("NODE_ENV")
        #expect(store.revealed["NODE_ENV"] == "production")
        store.setVisible(false)
        #expect(store.revealed.isEmpty)
        store.setVisible(true)
        store.toggleEnv("NODE_ENV")
        #expect(!store.revealed.isEmpty)
        store.select(store.rows[1].id)
        #expect(store.revealed.isEmpty)
    }

    @Test func sheetBindingsKeepHiddenDraftAndDismissRequests() async throws {
        let (fixture, stores) = try await Fixture.watchingContainers()
        defer { fixture.model.shutdown() }
        let store = stores.containers
        store.startPull("alpine")
        try await fixture.waitUntil { store.pull.running }
        store.present(.run, image: "draft")
        store.setVisible(false)
        #expect(store.sheet == .run && store.snapshot.image == "draft")
        store.setVisible(true)
        #expect(store.sheet == .run && store.snapshot.image == "draft")
        #expect(store.pull.running)
        store.cancelPull()
        store.sheet = nil
        store.request("app", .stopAll)
        #expect(store.pending != nil)
        store.pending = nil
        #expect(store.snapshot.pending == nil)
    }
}
