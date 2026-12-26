// Tests file listing revisions, selection and stale actions. An unnotified Bridge lets Rust advance
// independently of the store. StaleFilePage supplies mismatched revisions on demand.
import Foundation
import os
import RokanCore
@testable import RokanKit
import Testing

final class StaleFilePage: Files, @unchecked Sendable {
    let stale = OSAllocatedUnfairLock(initialState: 0)

    let copied = OSAllocatedUnfairLock(initialState: 0)

    override func focusedState(knownSelection: UInt64?) -> FileBrowser {
        let result = super.focusedState(knownSelection: knownSelection)
        copied.withLock { $0 += result.selection.count + result.indexes.count }
        return result
    }

    override func rows(session: String, offset: UInt32, limit: UInt32) -> FilesPage {
        let page = super.rows(session: session, offset: offset, limit: limit)
        return stale.withLock { stale in
            guard stale > 0 else { return page }
            stale -= 1
            return FilesPage(revision: page.revision + 1, rows: page.rows)
        }
    }
}

@MainActor final class FilesStoreTests {
    private let fixture: Fixture
    private let stores: Stores
    private let host = Fixture.Showcase.hosts[0]
    private var files: FilesStore { stores.files }

    init() async throws { (fixture, stores) = try await Fixture.stores(Fixture.showcase) }
    isolated deinit { fixture.model.shutdown() }

    private func openSession() async throws -> String {
        try await fixture.opened(stores, host: host).session
    }

    private func tab(_ session: String) throws -> String {
        try #require(stores.sessions.snapshot.tabs.first { $0.leaves.contains(session) }).id
    }

    @Test func theStoreFollowsTheFocusedSshSession() async throws {
        #expect(files.session == nil && files.snapshot.status == .none)
        #expect(!files.snapshot.columns.isEmpty && files.place == nil)
        let a = try await openSession()
        #expect(files.snapshot.path == "/home/mock" && files.snapshot.shown == 7)
        #expect(files.place == FilesPlace(session: a, dir: "/home/mock", visit: files.snapshot.visit))
        let b = stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        try await fixture.waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == b }?.status == .connected && files.session == b
        }
        #expect(files.snapshot == files.files.state(session: b) && files.snapshot.status == .none)
        stores.sessions.selectTab(tab: try tab(a))
        try await fixture.waitUntil { files.session == a }
        #expect(files.snapshot == files.files.state(session: a) && files.snapshot.path == "/home/mock")
        stores.sessions.selectTab(tab: try tab(b))
        try await fixture.waitUntil { files.session == b }
        #expect(files.snapshot == files.files.state(session: b))
        stores.sessions.openLocal()
        try await fixture.waitUntil { files.session == nil }
        #expect(files.snapshot.status == .none && files.place == nil)
    }

    @Test func idsThatDifferOnlyByNormalizationStayApart() async throws {
        let session = try await openSession()
        let (composed, decomposed) = ("caf\u{E9}", "cafe\u{301}")
        for name in [composed, decomposed] {
            let entry = MockEntry.file(size: 1, modified: 1_700_000_000, mode: 0o644)
            #expect(fixture.app.mockPut(connection: host, path: "/home/mock/\(name)", entry: entry))
        }
        #expect(await files.refresh(session: session).message == nil)
        let index = { [files] (name: String) in
            (0..<Int(files.snapshot.shown)).first { files.row(at: $0)?.id.utf8.elementsEqual(name.utf8) == true }
        }
        let (first, second) = (try #require(index(composed)), try #require(index(decomposed)))
        files.select(rows: [first])
        #expect(files.selectedRows == [first])
        #expect(files.selection.map { Array($0.utf8) } == [Array(composed.utf8)])
        files.select(rows: [second])
        #expect(files.selectedRows == [second])
        #expect(files.selection.map { Array($0.utf8) } == [Array(decomposed.utf8)])
        #expect(fixture.app.mockPut(connection: host, path: "/home/mock/aaa", entry: .file(size: 1, modified: 1_700_000_000, mode: 0o644)))
        #expect(await files.refresh(session: session).message == nil)
        let moved = try #require(index(decomposed))
        #expect(moved == second + 1)
        #expect(files.selection.map { Array($0.utf8) } == [Array(decomposed.utf8)])
        #expect(files.selectedRows == [moved])
    }

    @Test func sessionNotificationsReuseThePublishedSelection() async throws {
        _ = try await openSession()
        let bridge = ManualBridge()
        let double = StaleFilePage(unsafeFromHandle: fixture.app.files().uniffiCloneHandle())
        let store = FilesStore(files: double, bridge: bridge.bridge)
        let all = IndexSet(integersIn: 0..<Int(store.snapshot.shown))
        store.select(rows: all)
        double.copied.withLock { $0 = 0 }
        for _ in 0..<10 { bridge.notify(.sessions) }
        #expect(double.copied.withLock { $0 } == 0)
        #expect(!all.isEmpty && store.selectedRows == all)
    }

    @Test func twoStalePagesDropIndexesUntilTheNextHeader() async throws {
        let double = StaleFilePage(unsafeFromHandle: fixture.app.files().uniffiCloneHandle())
        let files = FilesStore(files: double, bridge: fixture.bridge)
        let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await fixture.waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected && files.session == session
        }
        #expect(await files.open(session: session).message == nil)
        try await fixture.waitUntil { files.snapshot.status == .ready }
        let snapshot = files.snapshot
        files.select(ids: ["releases"], at: try #require(files.place))
        double.stale.withLock { $0 = 2 }
        #expect(files.row(at: 1) == nil)
        #expect(files.rowsCalls == 2)
        #expect(files.selection == ["releases"] && files.selectedRows.isEmpty)
        files.refresh()
        #expect(files.snapshot == snapshot && files.selection == ["releases"])
        #expect(files.selectedRows == [1])
    }

    @Test func aSelectionWhoseFetchMeetsARelistKeepsTheLocatedSelection() async throws {
        let session = try await openSession()
        for n in 0..<450 {
            let entry = MockEntry.file(size: UInt64(n + 1) * 10, modified: 1_700_000_000, mode: 0o644)
            #expect(fixture.app.mockPut(connection: host, path: "/home/mock/releases/41/f\(n)", entry: entry))
        }
        let files = FilesStore(files: fixture.app.files(), bridge: Bridge())
        #expect(await files.go(session: session, path: "/home/mock/releases/41").message == nil)
        #expect(files.snapshot.shown == 450)
        let first = try #require(files.row(at: 0))
        files.select(rows: [0])
        #expect(files.selection == [first.id])
        let entry = MockEntry.file(size: 1, modified: 1_700_000_000, mode: 0o644)
        #expect(fixture.app.mockPut(connection: host, path: "/home/mock/releases/41/a.txt", entry: entry))
        try await fixture.app.files().refresh(session: session)
        let revision = files.snapshot.revision
        #expect(files.row(at: 300) == nil)
        #expect(files.snapshot.revision != revision && files.selection == [first.id])
        #expect(files.selectedRows == [1])
        #expect(await files.setSort(column: "size", ascending: false).message == nil)
        #expect(files.row(at: 0)?.size == 4500)
    }

    @Test func rowActionsCarryTheirPlace() async throws {
        let session = try await openSession()
        let old = try #require(files.place)
        #expect(await files.go(session: session, path: "/home/mock/logs").message == nil)
        #expect(await files.go(session: session, path: "/home/mock").message == nil)
        let place = try #require(files.place)
        #expect(place.dir == old.dir && place.visit != old.visit)
        let lists = fixture.app.mockCalls(call: MockCall.filesList)
        #expect(await files.enter(at: old, row: "releases").message == L("files-list-changed"))
        #expect(fixture.app.mockCalls(call: MockCall.filesList) == lists)
        #expect(files.snapshot.path == "/home/mock")
        #expect(await files.makeFolder(at: place, name: "x").message == nil)
        let now = try #require(files.place)
        files.select(ids: ["x"], at: now)
        #expect(files.selection == ["x"])
    }
}
