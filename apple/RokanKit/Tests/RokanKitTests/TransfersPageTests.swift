// Tests transfer filters, bulk commands and detail presentation over mock downloads.
// Use a single transfer slot when a check depends on which row starts first.
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor struct TransfersPageTests {
    private let local = FileManager.default.temporaryDirectory.appending(path: "rokan-transfers-page-tests").path

    private func make() async throws -> (Fixture, Stores, WindowState, TransfersPageModel) {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let window = WindowState()
        return (fixture, stores, window, TransfersPageModel(store: stores.transfers, status: window.transfersStatus))
    }

    private func download(_ name: String, _ stores: Stores, _ fixture: Fixture, host: Int = 0) async throws {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[host])
        let rows = [try fixture.fileID(stores.files, named: name)]
        #expect(await stores.transfers.download(at: place, rows: rows, to: local).message == nil)
    }

    @Test func scopeRowsSetTheFilter() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        #expect(await store.setParallel(1).message == nil)
        try await download("notes.txt", stores, fixture, host: 0)
        try await download("notes.txt", stores, fixture, host: 1)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        #expect(fixture.app.mockTransferStep(index: 0, step: .failed))
        try await fixture.waitUntil { store.snapshot.failed == 1 }
        model.setScope(.failed)
        #expect(store.snapshot.filter.scope == .failed)
        #expect(store.rows(.page).map(\.state) == [.failed])
        model.setScope(.all)
        #expect(store.pages(.page).count == 2)
    }

    @Test func searchCombinesWithScopeAndLeavesThePanelUnfiltered() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        try await download("notes.txt", stores, fixture)
        model.search("missing")
        #expect(model.empty == .noMatch)
        #expect(model.store.pages(.panel).count == 1)
        model.search("NOTES")
        #expect(model.empty == .none)
        model.setScope(.failed)
        #expect(model.empty == .noMatch)
    }

    @Test func directionAndHostToggleOff() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        try await download("notes.txt", stores, fixture)
        model.toggleDirection(.upload)
        #expect(store.snapshot.filter.direction == .upload)
        #expect(store.pages(.page).isEmpty)
        model.toggleDirection(.upload)
        #expect(store.snapshot.filter.direction == nil)
        let connection = try #require(store.pages(nil).first).connection
        model.setHost(connection)
        #expect(store.snapshot.filter.connection == connection)
        model.setHost(connection)
        #expect(store.snapshot.filter.connection == nil)
    }

    @Test func theBulkButtonFollowsTheQueue() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        let idle = model.bulk
        #expect(idle == TransfersPageModel.Bulk(resume: false, enabled: false))
        try await download("notes.txt", stores, fixture)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: false, enabled: true))
        model.performBulk(idle)
        #expect(stores.transfers.snapshot.paused == 0)
        model.performBulk(model.bulk)
        #expect(stores.transfers.snapshot.paused == 1)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: true, enabled: true))
        model.performBulk(model.bulk)
        #expect(stores.transfers.snapshot.paused == 0)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: false, enabled: true))
    }

    @Test func theBulkButtonRunsTheCommandItShowed() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        #expect(await store.setParallel(1).message == nil)
        try await download("notes.txt", stores, fixture, host: 0)
        try await download("notes.txt", stores, fixture, host: 1)
        let (first, second) = (store.allRows[0].id, store.allRows[1].id)
        store.pause(first)
        let shown = model.bulk
        #expect(shown == TransfersPageModel.Bulk(resume: false, enabled: true))
        store.pause(second)
        #expect(store.snapshot.paused == 2)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: true, enabled: true))
        model.performBulk(shown)
        #expect(store.snapshot.paused == 2)
    }

    @Test func theParallelDropdownSavesAndShowsFailures() async throws {
        let (fixture, stores, window, model) = try await make()
        defer { fixture.model.shutdown() }
        #expect(TransfersPageModel.parallelChoices == [1, 2, 3, 4, 5, 6])
        await model.setParallel(5)
        try await fixture.waitUntil { stores.transfers.snapshot.parallel == 5 }
        #expect(window.transfersStatus.error == nil)
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        await model.setParallel(3)
        #expect(window.transfersStatus.error?.isEmpty == false)
        await model.setParallel(2)
        #expect(window.transfersStatus.error == nil)
    }

    @Test func theConflictDropdownSaves() async throws {
        let (fixture, stores, window, model) = try await make()
        defer { fixture.model.shutdown() }
        await model.setConflict(.overwrite)
        try await fixture.waitUntil { stores.transfers.snapshot.conflict == .overwrite }
        await model.setConflict(.skip)
        try await fixture.waitUntil { stores.transfers.snapshot.conflict == .skip }
        #expect(window.transfersStatus.error == nil)
    }

    @Test func emptyAndNoMatchStates() async throws {
        let (fixture, stores, _, model) = try await make()
        defer { fixture.model.shutdown() }
        #expect(model.empty == .noTransfers)
        try await download("notes.txt", stores, fixture)
        #expect(model.empty == TransfersPageModel.Empty.none)
        model.setScope(.failed)
        #expect(model.empty == .noMatch)
    }

    @Test func theDetailShowsOnlyWhatHasData() async throws {
        let (fixture, stores, _, _) = try await make()
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        #expect(await store.setParallel(1).message == nil)
        try await download("notes.txt", stores, fixture, host: 0)
        try await download("notes.txt", stores, fixture, host: 1)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        #expect(fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 68)))
        try await fixture.waitUntil { store.allRows.contains { $0.percent == 68 } }
        let running = try #require(store.allRows.first { $0.percent == 68 })
        let queued = try #require(store.allRows.first { $0.state == .queued })

        store.selection = queued.id
        let waiting = TransferDetailModel(row: queued, detail: store.detail, peers: store.snapshot.peers, now: Date())
        let ids = waiting.lines.map(\.id)
        #expect(!ids.contains("speed"))
        #expect(!ids.contains("files"))
        #expect(ids.contains("status"))
        #expect(waiting.lines.allSatisfy { !$0.value.isEmpty })
        #expect(waiting.lines.first { $0.id == "remote" }?.value == queued.from)
        #expect(waiting.lines.first { $0.id == "local" }?.value == queued.to)
        #expect(waiting.lines.first { $0.id == "host" }?.value == queued.host)
        #expect(waiting.skipped.isEmpty)
        #expect(waiting.failures.isEmpty)
        #expect(waiting.actions == queued.actions.filter { $0 != .copyRemotePath })

        store.selection = running.id
        let moving = TransferDetailModel(row: running, detail: store.detail, peers: store.snapshot.peers, now: Date())
        #expect(moving.fraction == 0.68)
        #expect(moving.amount == "68 / 100 B")
        #expect(!moving.lines.contains { $0.id == "files" })
    }

    @Test func aFolderDetailListsItsFiles() async throws {
        let (fixture, stores, _, _) = try await make()
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        try await download("logs", stores, fixture)
        try await fixture.waitUntil { fixture.app.mockTransfers() > 0 }
        let row = try #require(store.pages(nil).first)
        store.selection = row.id
        let detail = try #require(store.detail)
        let model = TransferDetailModel(row: row, detail: detail, peers: store.snapshot.peers, now: Date())
        #expect(model.lines.first { $0.id == "files" }?.value == "\(detail.files)")
        #expect(model.lines.first { $0.id == "files" }?.title == L("ui-transfers-files"))
    }

    private func row(
        _ id: String, _ state: TransferState, connection: String = "c", started: Int64? = nil, finished: Int64? = nil,
        rate: UInt64 = 0, rates: [UInt64?] = [], average: String = ""
    ) -> TransferRow {
        TransferRow(
            id: id, name: "\(id).tar.gz", folder: false, direction: .download, connection: connection, host: "db-1",
            from: "/var/backups/", to: "~/Downloads/", state: state, tone: .normal, status: "", note: "", total: 1000, moved: 680, rate: rate,
            started: started, finished: finished, doneAt: finished == nil ? "" : "13:12", size: "1 KB", percent: 68, speed: rate > 0 ? "2 B/s" : "", eta: "",
            rates: rates, average: average, transferred: "680 B", actions: [.pause, .remove, .copyRemotePath]
        )
    }

    @Test func theDetailFollowsTheDesign() throws {
        let date = try #require(Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: 10, hour: 14, minute: 0)))
        let at = Int64(date.timeIntervalSince1970)
        let rates: [UInt64?] = Array(repeating: nil, count: 57) + [1, 2, 3]
        let moving = row("a", .running, started: at, rate: 2, rates: rates, average: "2 B/s")
        let peers = [row("b", .queued), row("c", .done, finished: at + 60), row("d", .failed)]
        let model = TransferDetailModel(row: moving, detail: nil, peers: peers, now: Date(timeIntervalSince1970: TimeInterval(at + 60)))
        #expect(model.progress == "68%")
        #expect(model.amount == "680 / 1000 B")
        #expect(model.chart?.above.map(\.values) == [rates.map { $0.map { Double($0) } }])
        let speeds = [L("ui-transfers-speed-current", ["speed": "2 B/s"]), L("ui-transfers-speed-average", ["speed": "2 B/s"])]
        #expect(model.speeds == speeds.joined(separator: " · "))
        #expect(model.lines.map(\.id) == ["host", "remote", "local", "started", "finish", "protocol", "connection", "rate", "resume", "check"])
        #expect(model.lines.first { $0.id == "check" }?.value == L("ui-transfers-check-size"))
        let verified = TransferDetail(files: 1, finished: 0, verified: true, skipped: [], failures: [])
        let resumed = TransferDetailModel(row: moving, detail: verified, peers: peers, now: Date())
        #expect(resumed.lines.first { $0.id == "check" }?.value == L("ui-transfers-check-sha256"))
        #expect(model.download && !model.revealable)
        #expect(model.lines.first { $0.id == "started" }?.value == "14:00:00")
        #expect(model.lines.first { $0.id == "finish" }?.value == "14:03:40")
        #expect(model.peers.map(\.id) == ["b", "c", "d"])
        #expect(model.peers.map(\.time) == [L("ui-transfers-scope-queued"), "13:12", L("ui-transfers-scope-failed")])
        #expect(model.peers.first?.text == "b.tar.gz · 1 KB")
        let done = TransferDetailModel(row: peers[1], detail: nil, peers: [], now: Date())
        #expect(done.fraction == nil)
        #expect(done.lines.first?.value == L("ui-transfers-scope-done") + " · 13:12")
        let idle = TransferDetailModel(row: peers[0], detail: nil, peers: [], now: Date())
        #expect(idle.chart == nil)
        #expect(idle.speeds.isEmpty)
        #expect(!idle.lines.contains { ["started", "finish"].contains($0.id) })
    }
}
