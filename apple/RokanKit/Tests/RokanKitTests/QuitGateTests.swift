import Foundation
import RokanCore
import RokanKit
import Testing

@MainActor final class Latch {
    private(set) var entered = false
    private var opened = false
    private var waiting: CheckedContinuation<Void, Never>?

    func wait() async {
        entered = true
        guard !opened else { return }
        await withCheckedContinuation { waiting = $0 }
    }

    func open() {
        opened = true
        waiting?.resume()
        waiting = nil
    }
}

@MainActor struct QuitGateTests {
    @Test func immediateRepliesLeaveCompletionToTheCaller() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let gate = QuitGate(tray: stores.tray, confirmer: AnsweringConfirmer(true))
        #expect(gate.request(settle: nil) { _ in Issue.record("Unexpected reply") } == .go)
        #expect(!gate.relaunch { Issue.record("Unexpected install") })
    }

    @Test(arguments: [true, false]) func settlingCompletesTheOriginalReply(idle: Bool) async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let session = stores.sessions.openLocal()
        let confirmer = AnsweringConfirmer(false)
        let gate = QuitGate(tray: stores.tray, confirmer: confirmer)
        let settle = Latch()
        var done: [Bool] = []
        #expect(gate.request(settle: { await settle.wait() }) { done.append($0) } == .wait)
        #expect(gate.pending)
        try await fixture.waitUntil { settle.entered }
        #expect(done.isEmpty)
        if idle { stores.sessions.closeSession(session: session) }
        settle.open()
        try await fixture.waitUntil { !done.isEmpty }
        #expect(done == [idle] && !gate.pending)
        #expect(confirmer.asked.count == (idle ? 0 : 1))
    }

    @Test(arguments: [true, false]) func presentationIsHeldWhileAsking(answer: Bool) async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let silent = TrayStore(tray: fixture.app.tray(), bridge: Bridge())
        stores.sessions.openLocal()
        let confirmer = AnsweringConfirmer(answer)
        confirmer.hold()
        let gate = QuitGate(tray: silent, confirmer: confirmer)
        var holds: [String] = []
        gate.hold = { holds.append("\($0) after \(confirmer.asked.count)") }
        var done: [Bool] = []
        let step = gate.request(settle: nil) { done.append($0) }
        guard case .ask = step else { Issue.record("Expected a deferred confirmation"); return }
        try await fixture.waitUntil { confirmer.asked.count == 1 }
        #expect(holds == ["true after 0"] && gate.pending)
        #expect(confirmer.asked[0].identifier == "quit-busy")
        #expect(confirmer.asked[0].cancel == L("ui-cancel"))
        #expect(gate.request(settle: nil) { _ in Issue.record("Duplicate reply") } == .refuse)
        confirmer.release()
        try await fixture.waitUntil { !done.isEmpty }
        #expect(done == [answer] && !gate.pending)
        #expect(holds == ["true after 0", "false after 1"])
    }

    @Test func relaunchUsesTheLanguageAtPresentation() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let (fixture, stores) = try await Fixture.stores(Fixture.populated)
            defer { fixture.model.shutdown() }
            stores.sessions.openLocal()
            let other = RokanCore.App.mock(scenario: Fixture.populated, listener: Bridge().listener)
            defer { other.shutdown() }
            let confirmer = AnsweringConfirmer(false)
            let gate = QuitGate(tray: stores.tray, confirmer: confirmer)
            gate.hold = { held in
                if held { other.start(system: SystemInfo(locale: "zh-Hans", preferredScale: 100)) }
            }
            #expect(gate.relaunch { Issue.record("Unexpected relaunch") })
            try await fixture.waitUntil { !gate.pending }
            #expect(currentLanguage() == "zh-Hans")
            #expect(confirmer.asked.first?.title == L("ui-update-relaunch-title"))
            #expect(confirmer.asked.first?.message == L("ui-update-relaunch-busy", ["transfers": "0", "local": "1"]))
        }
    }

    @Test(arguments: [true, false]) func relaunchOnlyInvokesInstallAfterApproval(answer: Bool) async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let session = stores.sessions.openLocal()
        let confirmer = AnsweringConfirmer(answer)
        let gate = QuitGate(tray: stores.tray, confirmer: confirmer)
        gate.hold = { if $0 { stores.sessions.closeSession(session: session) } }
        var installs = 0
        #expect(gate.relaunch { installs += 1 })
        try await fixture.waitUntil { !gate.pending }
        #expect(installs == (answer ? 1 : 0))
        #expect(confirmer.asked.map(\.identifier) == ["update-relaunch"])
    }
}
