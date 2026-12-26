// Tests transfer conflict presentation and answers. Identify attempts by effect because mock arrival order
// can vary. Swift may see both sides in the first snapshot, leaving the empty-to-filled transition to Rust tests.
// Edited copies need a real wait past the quiet period.
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor final class ConflictTests {
    private let fixture: Fixture
    private let stores: Stores
    private var store: TransfersStore { stores.transfers }

    init() async throws { (fixture, stores) = try await Fixture.stores(Fixture.showcase) }
    isolated deinit { fixture.model.shutdown() }

    private let local = FileManager.default.temporaryDirectory.appending(path: "rokan-conflict-tests").path

    private func download(at place: FilesPlace, _ name: String) async throws {
        let rows = [try fixture.fileID(stores.files, named: name)]
        #expect(await stores.transfers.download(at: place, rows: rows, to: local).message == nil)
    }

    private func raise(index: UInt32) async throws -> TransferConflict {
        #expect(fixture.app.mockTransferStep(index: index, step: .exists))
        try await fixture.waitUntil { store.pendingConflict != nil }
        return try #require(store.pendingConflict)
    }

    private func startNotes() async throws -> FilesPlace {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        try await download(at: place, "notes.txt")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        return place
    }

    @Test func theLineNamesTheDirectionAndHost() async throws {
        let model = ConflictModel(store: store)
        #expect(model.line == nil)
        _ = try await startNotes()
        let other = try await fixture.opened(stores, host: Fixture.Showcase.hosts[1])
        try await download(at: other, "notes.txt")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 2 }
        let first = try await raise(index: 0)
        #expect(fixture.app.mockTransferStep(index: 1, step: .exists))
        try await fixture.waitUntil { model.waiting == 1 }
        let line = { [store] (conflict: TransferConflict) throws -> String in
            let row = try #require(store.row(conflict.transfer))
            #expect(row.direction == .download && !row.host.isEmpty)
            return "\(L("ui-transfers-download")) · \(row.host)"
        }
        #expect(model.front?.id == first.id)
        let shown = model.line
        #expect(shown == (try line(first)))
        model.answer(.skip, for: first.id)
        try await fixture.waitUntil { model.front?.id != first.id }
        let second = try #require(model.front)
        #expect(store.row(second.transfer)?.state == .waiting)
        #expect(model.line == (try line(second)))
        #expect(model.line != shown)
    }

    @Test func detailsArriveInPlace() async throws {
        let model = ConflictModel(store: store)
        var seen: [TransferConflict] = []
        fixture.bridge.on(.transfers) { if let front = model.front { seen.append(front) } }
        _ = try await startNotes()
        #expect(fixture.app.mockLocal(path: "\(local)/notes.txt", size: 10))
        #expect(seen.isEmpty)
        #expect(fixture.app.mockTransferStep(index: 0, step: .exists))
        try await fixture.waitUntil { model.front?.existing.isEmpty == false && model.front?.incoming.isEmpty == false }
        let first = try #require(seen.first)
        #expect(seen.allSatisfy { $0.id == first.id })
        #expect(model.front?.id == first.id && model.waiting == 0)
    }

    @Test(arguments: [false, true]) func folderConflictScopesRemainingFiles(stale: Bool) async throws {
        let place = try await startNotes()
        let model = ConflictModel(store: store)
        let single = try await raise(index: 0)
        #expect(model.front?.id == single.id && model.front?.others == false)
        if stale {
            try await download(at: place, "logs")
            try await fixture.waitUntil { fixture.app.mockTransfers() == 3 }
            #expect(fixture.app.mockTransferStep(index: 1, step: .exists))
            try await fixture.waitUntil { model.waiting == 1 }
            #expect(fixture.app.mockTransferStep(index: 2, step: .exists))
            store.remove(single.transfer)
            try await fixture.waitUntil { model.front?.more == 1 }
            let folder = try #require(model.front)
            #expect(model.front?.id == folder.id)
            model.tick(true, for: single.id)
            #expect(!model.rest)
            model.tick(true, for: folder.id)
            #expect(model.rest)
            model.tick(false, for: folder.id)
            model.answer(.skip, for: folder.id)
            try await fixture.waitUntil { store.pendingConflict?.id != folder.id }
            let rest = try #require(store.pendingConflict)
            #expect(rest.transfer == folder.transfer && rest.more == 0)
            let row = try #require(store.row(folder.transfer))
            #expect(row.state == .waiting)
            return
        }
        store.remove(single.transfer)
        try await download(at: place, "logs")
        try await fixture.waitUntil { fixture.app.mockTransfers() > 1 }
        let folder = try await raise(index: 1)
        #expect(folder.transfer != single.transfer)
        #expect(model.front?.id == folder.id)
        #expect(model.front?.others == true)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 3 }
        #expect(fixture.app.mockTransferStep(index: 2, step: .exists))
        try await fixture.waitUntil { model.front?.more == 1 }
        model.tick(true, for: folder.id)
        #expect(model.rest)
        model.answer(.skip, for: folder.id)
        try await fixture.waitUntil { store.pendingConflict == nil }
        #expect(store.row(folder.transfer)?.state != .waiting)
    }

    @Test func aWithdrawnRestOfferDropsItsTick() async throws {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        try await download(at: place, "logs")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 2 }
        let model = ConflictModel(store: store)
        let folder = try await raise(index: 0)
        model.tick(true, for: folder.id)
        #expect(model.offered && model.rest)
        #expect(fixture.app.mockTransferStep(index: 1, step: .failed))
        try await fixture.waitUntil { model.front?.id == folder.id && model.front?.others == false }
        #expect(!model.offered && !model.rest)
        model.answer(.overwrite, for: folder.id)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 3 }
        #expect(fixture.app.mockTransferStep(index: 2, step: .done))
        try await fixture.waitUntil { store.row(folder.transfer)?.state == .failed }
        store.retry(folder.transfer)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 4 }
        #expect(try await raise(index: 3).transfer == folder.transfer)
    }

    @Test func aChangedServerFileHasItsOwnTitle() async throws {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let notes = try fixture.fileID(stores.files, named: "notes.txt")
        let edited = Task { [store] in await store.edit(at: place, row: notes) }
        try await fixture.waitUntil { store.snapshot.total == 1 && fixture.app.mockTransfers() == 1 }
        let download = try #require(store.pages(nil).first)
        let copy = store.localPath(download.id)
        #expect(fixture.app.mockLocal(path: copy, size: 12))
        #expect(fixture.app.mockTransferStep(index: 0, step: .done))
        #expect(try await edited.value.get() == copy)

        #expect(fixture.app.mockLocal(path: copy, size: 20))
        let transfers = fixture.app.transfers()
        await transfers.checkEdits()
        try await Task.sleep(for: .milliseconds(1100))
        await transfers.checkEdits()
        try await fixture.waitUntil { store.allRows.contains { $0.direction == .upload } && fixture.app.mockTransfers() == 2 }
        let back = try await raise(index: 1)
        #expect(back.changed && ConflictModel.title(back) == L("ui-transfers-conflict-changed"))

        let path = "\(local)/plain.txt"
        #expect(fixture.app.mockLocal(path: path, size: 4))
        #expect(await store.upload(at: place, local: [path]).message == nil)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 3 }
        store.deferConflict(back.id)
        let plain = try await raise(index: 2)
        #expect(!plain.changed && ConflictModel.title(plain) == L("ui-replace-title", ["name": plain.name]))
    }
}
