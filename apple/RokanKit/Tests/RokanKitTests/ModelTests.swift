import Observation
import os
import RokanCore
import RokanKit
import Testing

@MainActor struct ModelTests {
    @Test func appliesOnlyChanges() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        try await Task.sleep(for: .milliseconds(100))
        let callbacks = Counter()
        fixture.bridge.on(.settings) { callbacks.value += 1 }
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking {
            _ = settings.snapshot
            _ = settings.theme
        } onChange: {
            changes.withLock { $0 += 1 }
        }

        fixture.bridge.listener.changed(model: .settings)
        try await fixture.waitUntil { callbacks.value == 1 }
        fixture.bridge.listener.changed(model: .settings)
        try await fixture.waitUntil { callbacks.value == 2 }
        #expect(changes.withLock { $0 } == 0)
    }
}
