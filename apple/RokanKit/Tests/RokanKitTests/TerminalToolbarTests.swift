import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor struct TerminalToolbarTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let store: SessionsStore

        static let kept = Fixture.Showcase.hosts[0]
        static let plain = Fixture.Showcase.hosts[1]

        static func make() async throws -> Scene {
            let fixture = try await Fixture.make(Fixture.showcase)
            #expect(fixture.app.mockKeep(connection: kept, on: true))
            return Scene(fixture: fixture, store: SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge))
        }

        func session(_ id: String) -> SessionView? {
            store.snapshot.sessions.first { $0.id == id }
        }

        func connect(_ connection: String, keeping: Bool) async throws -> SessionView {
            let id = store.connect(connection: connection)
            try await fixture.waitUntil { session(id)?.status == .connected && session(id)?.keeping == keeping }
            return try #require(session(id))
        }
    }

    @Test func endSessionIsOfferedOnlyForAKeptConnectedSession() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let kept = try await s.connect(Scene.kept, keeping: true)
        let plain = try await s.connect(Scene.plain, keeping: false)
        #expect(TerminalToolbar.more(for: kept) == [.commandBar, .endSession])
        #expect(TerminalToolbar.more(for: plain) == [.commandBar])
        #expect(TerminalToolbar.identifier(.endSession) == "toolbar-end-session")
        #expect(TerminalToolbar.label(.endSession) == "ui-action-end-session")
        #expect(s.fixture.app.mockDisconnect(session: kept.id))
        try await s.fixture.waitUntil { s.session(kept.id)?.status != .connected }
        #expect(TerminalToolbar.more(for: try #require(s.session(kept.id))) == [.commandBar])
    }

    @Test func endSessionAsksFirstAndPassesTheCapturedSessionAndGeneration() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let kept = try await s.connect(Scene.kept, keeping: true)
        let confirmer = AnsweringConfirmer(false)
        try #require(await finished(TerminalToolbar.endSession(kept, store: s.store, confirmer: confirmer)))
        #expect(s.fixture.app.mockCalls(call: MockCall.endKept) == 0)
        #expect(s.session(kept.id) != nil)
        let asked = try #require(confirmer.asked.last)
        #expect(asked.identifier == "session-end")
        #expect(asked.cancel == L("ui-cancel"))
        #expect(asked.action == "End Session")
        #expect(asked.title == "End this session?")

        confirmer.answer = true
        confirmer.hold()
        let ending = TerminalToolbar.endSession(kept, store: s.store, confirmer: confirmer)
        try await s.fixture.waitUntil { confirmer.asked.count == 2 }
        #expect(s.store.snapshot.ending == kept.id)
        let other = try await s.connect(Scene.kept, keeping: true)
        #expect(s.store.focusedSession?.id == other.id)
        confirmer.release()
        try #require(await finished(ending))
        #expect(s.fixture.app.mockCalls(call: MockCall.endKept) == 1)
        try await s.fixture.waitUntil { s.session(kept.id) == nil }
        #expect(s.session(other.id)?.status == .connected)
        #expect(s.store.snapshot.ending == nil)
        #expect(s.store.error == nil)
    }

    @Test func endButtonAndFailureFollowTabSelection() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        defer { _ = s.fixture.app.mockRelease(call: MockCall.endKept) }
        let a = try await s.connect(Scene.kept, keeping: true)
        let aTab = try #require(s.store.activeTab)
        let b = try await s.connect(Scene.kept, keeping: true)
        let bTab = try #require(s.store.activeTab)
        s.store.selectTab(tab: aTab.id)
        #expect(s.fixture.app.mockHold(call: MockCall.endKept))
        s.fixture.app.mockFailNext(call: MockCall.endKept)
        let ending = TerminalToolbar.endSession(a, store: s.store, confirmer: AnsweringConfirmer(true))
        try await s.fixture.waitUntil { s.fixture.app.mockCalls(call: MockCall.endKept) == 1 }
        #expect(s.store.snapshot.ending == a.id)

        s.store.selectTab(tab: bTab.id)
        let focused = try #require(s.store.focusedSession)
        #expect(focused.id == b.id)
        #expect(!TerminalToolbar.enabled(.endSession, store: s.store))
        #expect(TerminalToolbar.enabled(.duplicate, store: s.store))
        #expect(s.fixture.app.mockRelease(call: MockCall.endKept))
        try #require(await finished(ending))
        #expect(s.store.snapshot.ending == nil)
        #expect(s.store.error == nil)
        #expect(TerminalToolbar.failure(store: s.store, session: s.store.focusedSession) == nil)
        s.store.selectTab(tab: aTab.id)
        let back = try #require(s.store.focusedSession)
        #expect(back.id == a.id)
        #expect(TerminalToolbar.failure(store: s.store, session: back) == "Session end failed.")
        #expect(s.fixture.app.mockCalls(call: MockCall.endKept) == 1)
    }

    @Test func keepSessionExplainsTheKeptStateOrWhyNot() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let kept = try await s.connect(Scene.kept, keeping: true)
        let plain = try await s.connect(Scene.plain, keeping: false)
        #expect(TerminalToolbar.keepHelp(kept, agent: nil) == L("ui-session-kept-help"))
        #expect(TerminalToolbar.keepHelp(plain, agent: nil) == L("ui-keep-off-help"))
        var fallback = plain
        fallback.agentForwardingRefused = true
        #expect(TerminalToolbar.keepHelp(fallback, agent: nil) == L("ui-keep-off-help"))
        fallback.keepNotice = KeepNotice(text: "No agent on the server.", agent: true)
        #expect(TerminalToolbar.keepHelp(fallback, agent: nil) == "No agent on the server.")
        let stopped = MonitorAgent(state: .stopped, text: "agent", detail: nil, note: "", failed: false, others: 0)
        #expect(TerminalToolbar.keepHelp(fallback, agent: stopped) == L("ui-session-keep-ready"))
        fallback.keepNotice = KeepNotice(text: "Unsupported encoding.", agent: false)
        #expect(TerminalToolbar.keepHelp(fallback, agent: nil) == "Unsupported encoding.")
    }

    @Test func theTrailingStatusLeavesOutWhatIsUnknown() {
        #expect(TerminalToolbar.trailing(latency: "32 ms", grid: (cols: 132, rows: 38)) == ("32 ms", "132×38"))
        #expect(TerminalToolbar.trailing(latency: "", grid: nil) == (nil, nil))
    }
}
