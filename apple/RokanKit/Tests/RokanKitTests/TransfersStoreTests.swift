// Tests transfer queue snapshots, selection and file operations against the mock's in-memory local files.
// Start promised downloads one at a time so the latest mock attempt identifies the intended row.
import Foundation
import os
import RokanCore
import RokanKit
import Testing

@MainActor struct TransfersStoreTests {
    private let local = FileManager.default.temporaryDirectory.appending(path: "rokan-transfers-tests").path

    private func notes(_ stores: Stores, _ fixture: Fixture, host: String) async throws {
        let place = try await fixture.opened(stores, host: host)
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        #expect(await stores.transfers.download(at: place, rows: rows, to: local).message == nil)
    }

    @Test func theSnapshotFollowsTheQueue() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        try await notes(stores, fixture, host: Fixture.Showcase.hosts[0])
        #expect(store.snapshot.total == 1)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        #expect(fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 68)))
        try await fixture.waitUntil { store.pages(nil).first?.percent == 68 }
    }

    @Test func aRefusedEnqueueReturnsItsMessage() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let old = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        #expect(await stores.files.go(session: old.session, path: "/home/mock/logs").message == nil)
        #expect(await stores.files.go(session: old.session, path: "/home/mock").message == nil)
        let result = await stores.transfers.download(at: old, rows: rows, to: local)
        #expect(result.message == L("files-list-changed"))
        #expect(result.message?.isEmpty == false)
        #expect(stores.transfers.snapshot.total == 0)
    }

    @Test func anUnchangedSnapshotIsNotAssigned() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = store.snapshot } onChange: { changes.withLock { $0 += 1 } }
        store.refresh()
        store.refresh()
        #expect(changes.withLock { $0 } == 0)
    }

    @Test func anUploadIntoAFolderRowTargetsThatFolder() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let logs = try fixture.fileID(stores.files, named: "logs")
        let path = "\(local)/dropped.txt"
        #expect(fixture.app.mockLocal(path: path, size: 4))
        #expect(await store.upload(at: place, local: [path], into: logs).message == nil)
        let row = try #require(store.pages(nil).first)
        #expect(store.remotePath(row.id) == "/home/mock/logs/dropped.txt")
    }

    @Test func aDownloadToAPathReturnsItsRow() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let host = Fixture.Showcase.hosts[0]
        let place = try await fixture.opened(stores, host: host)
        let notes = try fixture.fileID(stores.files, named: "notes.txt")
        let path = "\(local)/promised/notes 2.txt"
        let id = try await store.download(at: place, row: notes, toPath: path).get()
        let row = try #require(store.row(id))
        #expect(store.localPath(id) == path)
        #expect(row.connection == host)
    }

    @Test func theEndOfARowFollowsRust() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        func promise(_ name: String) async throws -> (String, OSAllocatedUnfairLock<TransferEnd?>) {
            let row = try fixture.fileID(stores.files, named: name)
            let id = try await store.download(at: place, row: row, toPath: "\(local)/promised/\(name)").get()
            let end = OSAllocatedUnfairLock<TransferEnd?>(initialState: nil)
            Task { let ended = await store.end(of: id); end.withLock { $0 = ended } }
            return (id, end)
        }
        func state(_ id: String) -> TransferState? { store.row(id)?.state }

        let (done, doneEnd) = try await promise("notes.txt")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        #expect(fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 0)))
        try await fixture.waitUntil { state(done) == .running }
        #expect(doneEnd.withLock { $0 } == nil)
        #expect(fixture.app.mockTransferStep(index: 0, step: .done))
        try await fixture.waitUntil { doneEnd.withLock { $0 } == .done }
        try await fixture.waitUntil { state(done) == .done }

        let (failed, failedEnd) = try await promise("deploy.sh")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 2 }
        #expect(fixture.app.mockTransferStep(index: 1, step: .failed))
        try await fixture.waitUntil { failedEnd.withLock { $0 } != nil }
        try await fixture.waitUntil { state(failed) == .failed }
        let status = try #require(store.row(failed)).status
        #expect(!status.isEmpty)
        #expect(failedEnd.withLock { $0 } == .failed(reason: status))

        let (removed, removedEnd) = try await promise("backup.tar.gz")
        try await fixture.waitUntil { fixture.app.mockTransfers() == 3 }
        #expect(fixture.app.mockTransferStep(index: 2, step: .started(total: 100, offset: 0)))
        try await fixture.waitUntil { state(removed) == .running }
        #expect(removedEnd.withLock { $0 } == nil)
        store.remove(removed)
        try await fixture.waitUntil { removedEnd.withLock { $0 } == .removed }
        #expect(state(removed) == nil)
    }

    @Test func aSendReturnsTheTextOnceItsRowsAreDone() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let path = "\(local)/sent.txt"
        #expect(fixture.app.mockLocal(path: path, size: 4))
        let sent = OSAllocatedUnfairLock<Result<String, StoreError>?>(initialState: nil)
        let epoch = try #require(stores.sessions.snapshot.sessions.first { $0.id == place.session }).epoch
        Task { let result = await store.send(session: place.session, epoch: epoch, local: [path]); sent.withLock { $0 = result } }
        try await fixture.waitUntil { store.snapshot.total == 1 && fixture.app.mockTransfers() == 1 }
        #expect(sent.withLock { $0 } == nil)
        let row = try #require(store.pages(nil).first)
        #expect(row.direction == .upload)
        #expect(fixture.app.mockTransferStep(index: 0, step: .done))
        try await fixture.waitUntil { sent.withLock { $0 } != nil }
        #expect(try sent.withLock { $0 }?.get() == store.remotePath(row.id) + " ")
        #expect(store.remotePath(row.id).hasPrefix("/home/mock/.rokan-"))
    }

    @Test func aRefusedSendCarriesItsReason() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let epoch = try #require(stores.sessions.snapshot.sessions.first { $0.id == place.session }).epoch
        let result = await stores.transfers.send(session: place.session, epoch: epoch, local: ["\(local)/unregistered.txt"])
        #expect(result.message?.isEmpty == false)
        #expect(stores.transfers.snapshot.total == 0)
    }

    @Test func editReturnsTheLocalCopy() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let store = stores.transfers
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let notes = try fixture.fileID(stores.files, named: "notes.txt")
        let edited = OSAllocatedUnfairLock<Result<String, StoreError>?>(initialState: nil)
        Task { let result = await store.edit(at: place, row: notes); edited.withLock { $0 = result } }
        try await fixture.waitUntil { store.snapshot.total == 1 && fixture.app.mockTransfers() == 1 }
        let row = try #require(store.pages(nil).first)
        #expect(row.direction == .download)
        let path = store.localPath(row.id)
        #expect(fixture.app.mockLocal(path: path, size: 12))
        #expect(edited.withLock { $0 } == nil)
        #expect(fixture.app.mockTransferStep(index: 0, step: .done))
        try await fixture.waitUntil { edited.withLock { $0 } != nil }
        #expect(try edited.withLock { $0 }?.get() == path)
    }

    @Test func aRefusedEditCarriesItsReason() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let old = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let notes = try fixture.fileID(stores.files, named: "notes.txt")
        #expect(await stores.files.go(session: old.session, path: "/home/mock/logs").message == nil)
        #expect(await stores.files.go(session: old.session, path: "/home/mock").message == nil)
        let result = await stores.transfers.edit(at: old, row: notes)
        #expect(result.message == L("files-list-changed"))
        #expect(stores.transfers.snapshot.total == 0)
        #expect(fixture.app.mockTransfers() == 0)
    }

    @Test func savedSettingsShowAfterASettingsNotification() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let bridge = Bridge()
        let store = TransfersStore(transfers: fixture.app.transfers(), bridge: bridge)
        let parallel: UInt32 = store.snapshot.parallel == 5 ? 4 : 5
        try await fixture.app.transfers().setParallel(files: parallel)
        #expect(store.snapshot.parallel != parallel)
        bridge.listener.changed(model: .settings)
        try await fixture.waitUntil { store.snapshot.parallel == parallel }
    }
}
