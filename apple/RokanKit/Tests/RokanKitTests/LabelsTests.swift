// Labels follow the Rust language: L reads through Labels.shared so observers see a switch, the system locale
// resolves at start. Each LabelsTests test sets the one
// process-wide language, so it runs in a process of its own (an exit test, see Fixture).
import Observation
import os
import RokanCore
import RokanKit
import Testing

@MainActor struct LabelsTests {
    @Test func switchLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            #expect(L("ui-action-zoom-in") == "Zoom In")

            try await fixture.model.settings.setLanguage(.tag(tag: "zh-Hans"))
            try await fixture.waitUntil { Labels.shared.language == "zh-Hans" }
            #expect(L("ui-action-zoom-in") == "放大")

            let changes = OSAllocatedUnfairLock(initialState: 0)
            withObservationTracking { _ = L("ui-action-zoom-in") } onChange: { changes.withLock { $0 += 1 } }
            try await fixture.model.settings.setLanguage(.tag(tag: "en"))
            try await fixture.waitUntil { Labels.shared.language == "en" }
            #expect(changes.withLock { $0 } == 1)
            #expect(L("ui-action-zoom-in") == "Zoom In")
        }
    }

    @Test func systemResolves() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(.firstRun, locale: "zh_CN")
            defer { fixture.model.shutdown() }
            #expect(Labels.shared.language == "zh-Hans")
            #expect(fixture.model.settings.snapshot.language == .system)
        }
    }
}
