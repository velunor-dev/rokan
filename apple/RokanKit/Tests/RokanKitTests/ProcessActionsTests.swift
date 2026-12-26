// Tests process action authorization and stale results across confirmation and signal delivery.
// Release held questions and signals on failure paths so a failed expectation cannot strand the suite.
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing

@MainActor struct ProcessActionsTests {
    @MainActor private struct Scene {
        let rig = ProcessesRig()
        let window = WindowState()
        let confirmer = AnsweringConfirmer(true)
        let wording = ProcessConfirmation(title: "End \u{201C}b\u{201D}?", message: "PID 100, user app.")

        var actions: ProcessActions { ProcessActions(store: rig.store, window: window, confirmer: confirmer) }
        var store: ProcessesStore { rig.store }
        var signals: [String] { rig.stub.calls.filter { $0.hasPrefix("signal") } }
        var error: String? { window.processesStatus.error }

        init() {
            rig.store.claim(rig.owner, connection: "c")
            rig.stub.script {
                $0.menu = [.end, .kill]
                $0.confirmation = wording
            }
            rig.show(listing("c", .live, ["a", "b", "c"].map { processRow($0) }))
        }

        func perform(_ action: ProcessAction = .end, _ id: String = "b") -> Task<Void, Never>? {
            actions.perform(action, on: id, owner: rig.owner)
        }

        func run(_ task: Task<Void, Never>?) async throws {
            _ = try #require(task)
            try await rig.until { !window.processesPending }
        }

        func held(_ change: () -> Void) async throws {
            confirmer.hold()
            defer { confirmer.release() }
            _ = try #require(perform())
            try await rig.until { confirmer.asked.count == 1 }
            change()
            confirmer.release()
            try await rig.until { !window.processesPending }
        }

        func answer(_ signal: @escaping @Sendable () async throws -> ProcessSignalled) async throws {
            rig.stub.script { $0.signals = [signal] }
            try await run(perform())
        }
    }

    @Test func noConfirmationMeansNoQuestionAndNoSignal() {
        let s = Scene()
        s.rig.stub.script { $0.confirmation = nil }
        #expect(s.perform() == nil)
        #expect(s.confirmer.asked.isEmpty)
        #expect(s.signals.isEmpty)
        #expect(!s.window.processesPending)
    }

    @Test func aReplacedPanelAsksNothing() {
        let s = Scene()
        s.window.processesStatus.fail("denied")
        s.store.claim(UUID().uuidString, connection: "d")
        #expect(s.perform() == nil)
        #expect(s.rig.stub.count("confirmation") == 0)
        #expect(s.confirmer.asked.isEmpty)
        #expect(s.signals.isEmpty)
        #expect(s.error == "denied")
        #expect(!s.window.processesPending)
    }

    @Test func aRowThatIsNotDisplayedAsksNothing() {
        let s = Scene()
        s.window.processesStatus.fail("denied")
        #expect(s.perform(.end, "z") == nil)
        s.rig.show(listing("c", .live, [processRow("a")], revision: 2, filter: "a"))
        #expect(s.perform(.end, "b") == nil)
        #expect(s.rig.stub.count("confirmation") == 0)
        #expect(s.confirmer.asked.isEmpty)
        #expect(s.error == "denied")
    }

    @Test func cancelSendsNothing() async throws {
        let s = Scene()
        s.confirmer.answer = false
        try await s.run(s.perform())
        #expect(s.confirmer.asked.count == 1)
        #expect(s.signals.isEmpty)
        #expect(!s.window.processesPending)
    }

    @Test func confirmSendsOnce() async throws {
        let s = Scene()
        try await s.run(s.perform())
        #expect(s.signals == ["signal b end"])
        #expect(s.confirmer.asked == [
            Confirmation(
                title: s.wording.title, message: s.wording.message, action: L("ui-processes-end"), cancel: L("ui-cancel"),
                identifier: "processes-end"
            ),
        ])
        #expect(s.error == nil)
    }

    @Test func killAsksWithItsOwnTexts() async throws {
        let s = Scene()
        let wording = ProcessConfirmation(title: "Force kill \u{201C}b\u{201D}?", message: "PID 100, user app. KILL")
        s.rig.stub.script { $0.confirmation = wording }
        try await s.run(s.perform(.kill))
        #expect(s.rig.stub.calls.contains("confirmation b kill"))
        #expect(s.confirmer.asked == [
            Confirmation(
                title: wording.title, message: wording.message, action: L("ui-processes-kill"), cancel: L("ui-cancel"),
                identifier: "processes-kill"
            ),
        ])
        #expect(s.signals == ["signal b kill"])
    }

    @Test(arguments: ["row left", "new generation", "new connection", "filtered out", "panel released", "action withdrawn"])
    func aChangeAfterTheQuestionSendsNothing(change: String) async throws {
        let s = Scene()
        try await s.held {
            switch change {
            case "row left": s.rig.show(listing("c", .live, ["a", "c"].map { processRow($0) }, revision: 2))
            case "new generation": s.rig.show(listing("c", .live, ["2-a", "2-b", "2-c"].map { processRow($0) }, revision: 2))
            case "new connection":
                s.rig.stub.script { $0.state = listing("d", .live, ["a", "b", "c"].map { processRow($0) }, revision: 2) }
                s.store.follow("d", by: s.rig.owner)
            case "filtered out": s.rig.show(listing("c", .live, ["a"].map { processRow($0) }, revision: 2, filter: "a"))
            case "panel released": s.store.release(s.rig.owner)
            default: s.rig.stub.script { $0.menu = [] }
            }
        }
        if change == "row left" { #expect(s.confirmer.asked.count == 1) }
        if change == "new connection" || change == "panel released" { #expect(s.store.allRows.map(\.id) == ["a", "b", "c"]) }
        #expect(s.signals.isEmpty)
    }

    @Test func aSecondActionWhileOneIsPendingIsDropped() async throws {
        let s = Scene()
        let latch = Latch()
        s.confirmer.hold()
        defer {
            s.confirmer.release()
            latch.open()
        }
        _ = try #require(s.perform())
        try await s.rig.until { s.confirmer.asked.count == 1 }
        #expect(s.perform(.kill, "a") == nil)
        s.rig.stub.script { $0.signals = [{ await latch.wait(); return .sent }] }
        s.confirmer.release()
        try await s.rig.until { s.signals.count == 1 }
        #expect(s.perform(.kill, "c") == nil)
        latch.open()
        try await s.rig.until { !s.window.processesPending }
        #expect(s.confirmer.asked.count == 1)
        #expect(s.signals == ["signal b end"])
        try await s.run(s.perform(.kill, "c"))
        #expect(s.signals == ["signal b end", "signal c kill"])
    }

    @Test func staleSaysTheOutcomeIsUnknown() async throws {
        let s = Scene()
        try await s.answer { .stale }
        #expect(s.error == L("ui-processes-unknown"))
    }

    @Test func aResultForAnotherConnectionIsNotShown() async throws {
        let s = Scene()
        let latch = Latch()
        defer { latch.open() }
        s.rig.stub.script { $0.signals = [{ await latch.wait(); throw AppError.Failed(message: "denied") }] }
        _ = try #require(s.perform())
        try await s.rig.until { s.signals.count == 1 }
        s.rig.stub.script { $0.state = listing("d", .live, [], revision: 2) }
        s.store.follow("d", by: s.rig.owner)
        latch.open()
        try await s.rig.until { !s.window.processesPending }
        #expect(s.error == nil)
    }

    @Test func theNextActionClearsTheLastResult() async throws {
        let s = Scene()
        try await s.answer { throw AppError.Failed(message: "denied") }
        #expect(s.error == "denied")
        s.confirmer.answer = false
        #expect(s.perform() != nil)
        #expect(s.error == nil)
    }

    @Test func sentAndGoneShowNothing() async throws {
        let s = Scene()
        try await s.answer { .sent }
        #expect(s.error == nil)
        try await s.answer { .gone }
        #expect(s.error == nil)
        #expect(s.signals == ["signal b end", "signal b end"])
    }
}
