import Foundation
import RokanCore
import RokanKit
import Testing

@MainActor final class Counter {
    var value = 0
}

@MainActor final class Received {
    var value: (session: String, generation: UInt64, text: String, main: Bool)?
}

@MainActor struct BridgeTests {
    @Test func callbacksReadStateAndDeliverClipboardOnMain() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.app.settings()
        let seen = Counter()
        fixture.bridge.on(.settings) {
            if settings.state().uiScale == 120 { seen.value += 1 }
        }
        try await fixture.model.settings.setUiScale(120)
        try await fixture.waitUntil { seen.value > 0 }
        let bridge = fixture.bridge
        let received = Received()
        bridge.onClipboard { received.value = ($0, $1, $2, Thread.isMainThread) }
        let listener = bridge.listener
        await Task.detached { listener.clipboard(session: "s-1", generation: 7, text: "hé\nllo") }.value
        _ = try await Fixture.poll(until: .now + .seconds(2), { received.value != nil })
        let value = try #require(received.value)
        #expect(value.session == "s-1" && value.generation == 7)
        #expect(value.text == "hé\nllo" && value.main)
    }
}
