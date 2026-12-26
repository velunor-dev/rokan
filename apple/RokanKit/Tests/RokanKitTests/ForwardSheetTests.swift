import Foundation
import Observation
import os
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

private extension ForwardScene {
    var input: ForwardInput? { forwards.editing?.input }

    func host(_ id: String) -> String? {
        sheet.hosts.first { $0.value == id }?.title
    }

    func fill(name: String, port: String, target: (String, String)) {
        sheet.change {
            $0.name = name
            $0.port = port
            $0.targetHost = target.0
            $0.targetPort = target.1
        }
    }
}

@MainActor struct ForwardSheetTests {
    private let s: ForwardScene

    init() async throws {
        s = try await ForwardScene()
        await s.sheet.loadHosts()
    }

    private final class ProbedForwards: Forwards, @unchecked Sendable {
        let reads = OSAllocatedUnfairLock(initialState: 0)
        @MainActor let gate = HeldResponse()

        override func state() -> ForwardsSnapshot {
            reads.withLock { $0 += 1 }
            return super.state()
        }

        override func saveEdit(edit: ForwardEdit) async throws -> String {
            _ = await gate.waitIfHeld()
            return try await super.saveEdit(edit: edit)
        }
    }

    @Test func typingReusesTheTableAndReplacingAnEditRejectsItsSave() async throws {
        let probe = ProbedForwards(unsafeFromHandle: s.fixture.app.forwards().uniffiCloneHandle())
        let bridge = ManualBridge()
        let store = ForwardsStore(forwards: probe, bridge: bridge.bridge)
        let sheet = ForwardSheetModel(store: store) { _, _ in false }
        let id = Fixture.Showcase.forwards[0]
        store.beginEdit(id, origin: .page)
        let before = probe.reads.withLock { $0 }
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = store.snapshot.rows } onChange: { changes.withLock { $0 += 1 } }
        for _ in 0..<12 {
            sheet.change { $0.name += "a" }
            bridge.notify(.forwards)
        }
        #expect(probe.reads.withLock { $0 } == before)
        #expect(changes.withLock { $0 } == 0)
        probe.gate.hold()
        let saving = sheet.save()
        try await s.fixture.waitUntil { probe.gate.waiting }
        store.cancelEdit()
        store.beginEdit(id, origin: .page)
        let replacement = store.editing
        probe.gate.release()
        #expect(await !saving.value)
        #expect(store.editing == replacement && sheet.error == nil)
    }

    @Test func localBindingsConflictAcrossHostsButNotOnTheRemoteSide() async throws {
        let id = Fixture.Showcase.forwards[0]
        await s.forwards.start(id)
        let row = try #require(s.row(id))
        s.forwards.beginNew(origin: .page, connection: Fixture.Showcase.hosts[1])
        s.sheet.change { $0.port = String(row.port); $0.bind = row.bind }
        #expect(s.sheet.conflict?.contains(row.title) == true)
        #expect(await !s.sheet.save().value)
        s.sheet.change { $0.kind = .remote }
        #expect(s.sheet.conflict == nil)
        s.forwards.beginEdit(id, origin: .page)
        #expect(s.sheet.conflict == nil)
    }

    @Test func heldPortReportsConflictUntilReleased() async throws {
        s.forwards.beginNew(origin: .page, connection: Fixture.Showcase.hosts[0])
        var held = true
        let sheet = ForwardSheetModel(store: s.forwards) { _, port in held && port == 41234 }
        sheet.change { $0.port = "41234" }
        #expect(sheet.conflict == L("error-forward-port-in-use") && sheet.portError?.contains("41234") == true)
        held = false
        sheet.checkPort()
        #expect(sheet.conflict == nil)
        held = true
        #expect(await !sheet.save().value)
        #expect(sheet.conflict != nil)
        sheet.change { $0.port = "41235" }
        #expect(sheet.portError == nil)
    }

    @Test func newForwardUsesTheFilteredHostOrShowsTheHostPicker() async throws {
        s.page.newForward()
        #expect(s.input?.connection == "" && s.sheet.hostName.isEmpty)
        let host = Fixture.Showcase.hosts[6]
        s.forwards.setFilter(ForwardFilter(query: "", scope: .running, kind: nil, connection: host))
        s.page.newForward()
        #expect(s.input?.connection == host)
    }

    @Test func editingFromPageSavesTheRule() async throws {
        s.forwards.beginEdit(Fixture.Showcase.forwards[5], origin: .page)
        #expect(s.sheet.hostName == s.host(Fixture.Showcase.hosts[6]))
        s.forwards.cancelEdit()
        let id = Fixture.Showcase.forwards[0]
        s.forwards.beginEdit(id, origin: .page)
        s.sheet.change {
            $0.name = "Grafana 2"
            $0.port = "3001"
            $0.autoStart = true
        }
        #expect(await s.sheet.save().value)
        #expect(s.forwards.editing == nil && s.forwards.selection == id)
        let row = try #require(s.row(id))
        #expect(row.name == "Grafana 2" && row.listen == "127.0.0.1:3001")
        #expect(row.autoStart)
    }

    @Test func invalidPortCanBeCorrectedAfterHostListFailure() async throws {
        let failing = ForwardSheetModel(store: s.forwards) { _, _ in false }
        s.fixture.app.mockFailNext(call: MockCall.connections)
        await failing.loadHosts()
        #expect(failing.hosts.isEmpty)
        let reason = try #require(failing.error)
        #expect(reason != L("forward-invalid-port"))
        s.forwards.beginNew(origin: .page, connection: Fixture.Showcase.hosts[0])
        s.fill(name: "Bad", port: "0", target: ("127.0.0.1", "80"))
        #expect(await s.sheet.save().value == false)
        #expect(s.sheet.error == L("forward-invalid-port") && s.sheet.error(.port) == s.sheet.error && s.sheet.error(.host) == nil)
        s.fixture.app.mockFailNext(call: MockCall.connections)
        await s.sheet.loadHosts()
        #expect(s.sheet.hosts.isEmpty && s.sheet.error == L("forward-invalid-port"))
        s.sheet.change { $0.port = "8081" }
        #expect(s.sheet.error == nil)
        #expect(await s.sheet.save().value)
        #expect(s.sheet.error == nil && s.forwards.editing == nil)
    }

    @Test func savingADeletedForwardShowsTheReason() async throws {
        let id = Fixture.Showcase.forwards[3]
        s.forwards.selection = id
        s.page.newForward()
        #expect(s.input?.connection == Fixture.Showcase.hosts[1] && s.sheet.hostName == s.host(Fixture.Showcase.hosts[1]))
        s.forwards.cancelEdit()
        s.forwards.beginEdit(id, origin: .page)
        #expect(s.input?.connection == Fixture.Showcase.hosts[1])
        #expect(await s.stores.hosts.delete(ids: [Fixture.Showcase.hosts[1]], keep: []).message == nil)
        try await s.fixture.waitUntil { s.row(id) == nil }
        s.sheet.change { $0.name = "Gone" }
        #expect(await s.sheet.save().value == false)
        #expect(s.sheet.error == L("forward-not-found") && s.forwards.editing?.id == id)
        s.forwards.cancelEdit()
        #expect(s.forwards.editing == nil)
    }

    @Test func formShowsWhatRustMakesOfAChange() async throws {
        let host = Fixture.Showcase.hosts[0]
        s.forwards.beginNew(origin: .page, connection: host)
        s.fill(name: "Kept", port: "8080", target: ("db.internal", "5432"))
        #expect(s.sheet.preview == s.forwards.preview(try #require(s.input)) && !s.sheet.preview.description.isEmpty)
        s.sheet.change { $0.kind = .remote }
        #expect(s.input?.bind == "localhost" && s.sheet.showsTarget && !s.sheet.bindIsChoice)
        s.sheet.change { $0.kind = .dynamic }
        #expect(s.sheet.showsTarget == false && s.sheet.bindIsChoice)
        s.sheet.change { $0.kind = .local }
        let input = try #require(s.input)
        #expect(input.bind == "127.0.0.1" && input.name == "Kept" && input.port == "8080")
        #expect(input.targetHost == "db.internal" && input.targetPort == "5432")
    }

    @Test func doubleSaveSubmitsOnce() async throws {
        s.forwards.beginNew(origin: .page, connection: Fixture.Showcase.hosts[0])
        s.fill(name: "Once", port: "8200", target: ("127.0.0.1", "200"))
        let first = s.sheet.save()
        let second = s.sheet.save()
        let results = [await first.value, await second.value]
        #expect(results.filter { $0 }.count == 1)
        #expect(s.forwards.snapshot.total == 9)
        #expect(s.forwards.snapshot.rows.filter { $0.name == "Once" }.count == 1)
    }
}
