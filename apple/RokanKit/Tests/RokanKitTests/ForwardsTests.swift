import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor final class ForwardScene {
    let fixture: Fixture
    let stores: Stores
    let window = WindowState()
    let confirmer = AnsweringConfirmer(true)
    let pasteboard = RecordingPasteboard()
    let opener = RecordingOpener()
    let clock = ManualClock()
    lazy var sheet = ForwardSheetModel(store: forwards) { _, port in port == 41234 }

    init(_ scenario: MockScenario = Fixture.showcase) async throws {
        let (fixture, stores) = try await Fixture.stores(scenario)
        self.fixture = fixture
        self.stores = stores
        try await fixture.waitUntil { !stores.forwards.snapshot.loading }
    }

    isolated deinit { fixture.model.shutdown() }

    var forwards: ForwardsStore { stores.forwards }

    var page: ForwardsPageModel { ForwardsPageModel(forwards: forwards, window: window, confirmer: confirmer) }

    func row(_ id: String) -> ForwardRow? { forwards.snapshot.rows.first { $0.id == id } }

    func state(_ id: String, _ state: ForwardState) async throws {
        try await fixture.waitUntil { row(id)?.state == state }
    }

    func run(_ id: String) async throws {
        #expect(await forwards.start(id).message == nil)
        try await state(id, .running)
    }
}

@MainActor struct ForwardsTests {
    @MainActor private final class Done {
        var value = false
    }
    private let s: ForwardScene
    init() async throws { s = try await ForwardScene() }

    @Test(arguments: [false, true]) func stopEndsRunningOrFailedForward(failed: Bool) async throws {
        let id = Fixture.Showcase.forwards[0]
        try await s.run(id)
        if failed {
            #expect(s.fixture.app.mockForwardStep(forward: id, step: .gaveUp))
            try await s.state(id, .failed)
        }
        await s.forwards.stop(id)
        try await s.state(id, .stopped)
    }

    @Test func stoppingAStartAtItsPromptWithdrawsIt() async throws {
        let id = Fixture.Showcase.forwards[0]
        let prompts = s.stores.prompts
        let held = { (done: Done) in
            s.fixture.app.mockPromptNext(prompt: .password)
            Task {
                _ = await s.forwards.start(id)
                done.value = true
            }
        }

        let stopped = Done()
        held(stopped)
        try await s.fixture.waitUntil { !prompts.snapshot.pending.isEmpty && s.row(id)?.state == .starting }
        let stop = Done()
        Task {
            await s.forwards.stop(id)
            stop.value = true
        }
        try await s.fixture.waitUntil { s.row(id)?.state == .stopped && prompts.snapshot.pending.isEmpty && stopped.value && stop.value }

        let cancelled = Done()
        held(cancelled)
        try await s.fixture.waitUntil { !prompts.snapshot.pending.isEmpty && s.row(id)?.state == .starting }
        prompts.answerPassword(id: try #require(prompts.snapshot.pending.first).id, password: nil)
        try await s.fixture.waitUntil { cancelled.value }
        #expect(s.row(id)?.state == .stopped && s.row(id)?.detail == nil)
        #expect(prompts.snapshot.pending.isEmpty)
    }

    @Test func pageFiltersDoNotLimitStartAll() async throws {
        #expect(try await ForwardScene(Fixture.populated).page.content == .empty)

        let id = Fixture.Showcase.forwards[0]
        s.forwards.selection = id
        s.forwards.setFilter(ForwardFilter(query: "", scope: .stopped, kind: nil, connection: nil))
        #expect(s.forwards.selection == id && s.page.content == .table)
        s.page.choose(.failed)
        #expect(s.forwards.selection == nil && s.page.content == .noMatch)
        s.page.clearFilter()
        #expect(s.page.content == .table && s.page.chips.map(\.scope) == [.all, .running, .stopped, .failed])
        #expect(s.page.chips.map(\.count) == [8, 0, 8, 0])
        s.forwards.setFilter(ForwardFilter(query: "", scope: .running, kind: .dynamic, connection: nil))
        let dynamic = Int(s.forwards.snapshot.dynamic)
        #expect(dynamic < 8 && s.page.chips.map(\.count) == [dynamic, 0, dynamic, 0])
        s.page.clearFilter()
        s.page.choose(.failed)
        #expect(s.forwards.snapshot.rows.isEmpty, "Start all with every row filtered out")
        #expect(s.page.canStartAll)
        await s.page.startAll()
        try await s.fixture.waitUntil { s.forwards.snapshot.running == Fixture.Showcase.forwards.count }
        #expect(!s.page.canStartAll)
        await s.forwards.stopAll()
    }

    @Test func stopAllAsksFirst() async throws {
        let ids = [Fixture.Showcase.forwards[0], Fixture.Showcase.forwards[3]]
        #expect(s.page.canStopAll == false && s.forwards.snapshot.running == 0)
        for id in ids { try await s.run(id) }
        #expect(s.page.canStopAll && s.forwards.snapshot.running == 2)

        s.confirmer.answer = false
        await s.page.stopAll()
        #expect(s.confirmer.asked.map(\.identifier) == ["forwards-stop-all"])
        let message = try #require(s.confirmer.asked.first?.message)
        for id in ids {
            let row = try #require(s.row(id))
            #expect(message.contains(row.title))
        }
        #expect(ids.map { s.row($0)?.state } == [.running, .running])

        s.confirmer.answer = true
        await s.page.stopAll()
        #expect(s.confirmer.asked.count == 2)
        try await s.fixture.waitUntil { ids.allSatisfy { s.row($0)?.state == .stopped } }
        #expect(s.page.canStopAll == false && s.forwards.snapshot.running == 0)

        try await s.run(ids[0])
        #expect(s.fixture.app.mockForwardStep(forward: ids[0], step: .gaveUp))
        try await s.state(ids[0], .failed)
        #expect(s.forwards.snapshot.running == 0 && s.page.canStopAll)
    }
}
