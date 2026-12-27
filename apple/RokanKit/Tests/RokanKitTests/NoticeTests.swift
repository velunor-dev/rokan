// Tests notice posting, withdrawal, routing and lock redaction with snapshots and a mock backend.
// A fake center can suspend delivery across a lock without contacting the system notification service.
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing

@MainActor final class Center: NoticeCenter {
    private(set) var log: [String] = []
    private(set) var added: [[String]] = []
    private(set) var shown: [String] = []
    var hold = false
    private var held: CheckedContinuation<Void, Never>?
    var holding: Bool { held != nil }

    let authorization = HeldResponse()
    private(set) var requests = 0

    func authorized() async -> Bool {
        requests += 1
        return await authorization.waitIfHeld()
    }

    func add(id: String, title: String, subtitle: String, body: String) async {
        if hold {
            hold = false
            await withCheckedContinuation { held = $0 }
        }
        log.append("add \(id)")
        added.append([id, title, subtitle, body])
        shown = shown.filter { $0 != id } + [id]
    }

    func remove(_ ids: [String]) {
        log.append("remove \(ids.joined(separator: ","))")
        shown.removeAll { ids.contains($0) }
    }

    func removeAll() {
        log.append("removeAll")
        shown = []
    }

    func release() {
        held?.resume()
        held = nil
    }
}

@MainActor struct NoticeTests {
    @MainActor final class Flags {
        var active = true
        var key = true
    }

    @Test func watchingFollowsAppWindowPageAndDock() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let id = store.connect(connection: try await fixture.firstConnectionID)
        let shown = { store.snapshot.sessions.first { $0.id == id } }
        try await fixture.waitUntil { shown()?.status == .connected }
        #expect(store.focusedSession?.id == id)
        fixture.model.page = .terminal
        let flags = Flags()
        let window = WindowState()
        let watching = Watching(
            sessions: store.sessions, model: fixture.model, window: window, isAppActive: { flags.active },
            isWindowKey: { flags.key }
        )
        watching.update()
        let bell = { #expect(fixture.app.mockFeed(session: id, bytes: Data("\u{07}".utf8))) }
        bell()
        #expect(fixture.app.mockFeed(session: id, bytes: Data("\u{1b}]0;t1\u{07}".utf8)))
        try await fixture.waitUntil { shown()?.title == "t1" }
        #expect(shown()?.notice == nil)
        let changes: [(apply: () -> Void, undo: () -> Void)] = [
            ({ flags.active = false }, { flags.active = true }),
            ({ flags.key = false }, { flags.key = true }),
            ({ window.visible = false }, { window.visible = true }),
            ({ fixture.model.page = .overview }, { fixture.model.page = .terminal }),
            ({ window.maximized = [WindowState.layoutPage(.terminal)!] }, { window.maximized = [] }),
        ]
        for change in changes {
            change.apply()
            watching.update()
            bell()
            try await fixture.waitUntil { shown()?.notice != nil }
            change.undo()
            watching.update()
            try await fixture.waitUntil { shown()?.notice == nil }
        }
    }

    @Test func watchingStopsWhileLocked() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let id = store.connect(connection: try await fixture.firstConnectionID)
        let shown = { store.snapshot.sessions.first { $0.id == id } }
        try await fixture.waitUntil { shown()?.status == .connected }
        fixture.model.page = .terminal
        let watching = Watching(sessions: store.sessions, model: fixture.model, window: WindowState(), isAppActive: { true }, isWindowKey: { true })
        watching.update()
        let bell = { #expect(fixture.app.mockFeed(session: id, bytes: Data("\u{07}".utf8))) }
        bell()
        #expect(fixture.app.mockFeed(session: id, bytes: Data("\u{1b}]0;t1\u{07}".utf8)))
        try await fixture.waitUntil { shown()?.title == "t1" }
        #expect(shown()?.notice == nil)
        await fixture.model.lockApp()
        try await fixture.waitUntil { fixture.model.lock.locked }
        watching.update()
        bell()
        try await fixture.waitUntil { shown()?.notice != nil }
        await fixture.model.unlock(password: "pw")
        try await fixture.waitUntil { !fixture.model.lock.locked }
        watching.update()
        try await fixture.waitUntil { shown()?.notice == nil }
    }

    private func notice(_ id: String, _ serial: UInt64) -> SystemNotice {
        SystemNotice(id: id, serial: serial, title: "title \(id)", subtitle: "", body: "body \(id)")
    }

    private func settle(_ center: Center, _ count: Int) async throws {
        try await Fixture.waitUntil { center.log.count >= count }
        try await Task.sleep(for: .milliseconds(50))
    }

    @Test func deliveryChecksTheQueueAfterAuthorization() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let center = Center()
        let notifications = Notifications(center: center, app: fixture.app)
        center.authorization.hold()
        notifications.post(notice("a", 1))
        try await Fixture.waitUntil { center.requests == 1 }
        notifications.post(notice("a", 2))
        notifications.post(notice("b", 1))
        notifications.withdraw(["b"])
        center.authorization.release()
        try await settle(center, 2)
        #expect(center.log == ["add a", "remove b"])
        notifications.clear()
        #expect(center.shown.isEmpty)
    }

    @Test func lockedNoticesShowOnlyThePlaceholder() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let center = Center()
        let notifications = Notifications(center: center, app: fixture.app)
        notifications.post(notice("a", 1))
        notifications.post(notice("b", 1))
        try await settle(center, 2)
        let placeholder = [Notifications.placeholder, L("ui-notice-locked-title"), "", L("ui-notice-locked-body")]
        #expect(center.added == [placeholder, placeholder])
        notifications.withdraw(["a"])
        notifications.withdraw(["b"])
        try await settle(center, 4)
        #expect(center.log.suffix(2) == ["remove a", "remove b,\(Notifications.placeholder)"])
    }

    @Test func lockingReplacesWhatWasShown() async throws {
        let fixture = try await Fixture.unlocked(password: "test-password")
        defer { fixture.model.shutdown() }
        let center = Center()
        let notifications = Notifications(center: center, app: fixture.app)
        notifications.post(notice("a", 1))
        try await settle(center, 1)
        center.hold = true
        notifications.post(notice("b", 1))
        try await Fixture.waitUntil { center.holding }
        fixture.lockUnseen()
        notifications.lock()
        #expect(center.shown.isEmpty)
        center.release()
        try await settle(center, 5)
        #expect(center.log == ["add a", "removeAll", "add b", "removeAll", "add \(Notifications.placeholder)"])
        #expect(center.shown == [Notifications.placeholder])
        await fixture.model.unlock(password: "test-password")
        notifications.unlock()
        try await settle(center, 6)
        #expect(center.log.last == "remove \(Notifications.placeholder)" && center.shown.isEmpty)
        notifications.post(notice("c", 1))
        try await settle(center, 7)
        #expect(center.added.last == ["c", "title c", "", "body c"])
        notifications.withdraw(["a", "b", "c"])
        try await settle(center, 8)
        fixture.lockUnseen()
        notifications.lock()
        try await settle(center, 10)
        #expect(center.shown.isEmpty && center.log.suffix(2) == ["removeAll", "removeAll"])
    }

    @Test func aNoticeRightAfterALockIsThePlaceholder() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        let center = Center()
        let notifications = Notifications(center: center, app: fixture.app)
        notifications.post(notice("a", 1))
        fixture.lockUnseen()
        #expect(!fixture.model.lock.locked)
        try await settle(center, 1)
        #expect(center.shown == [Notifications.placeholder])
    }

    @Test func anEndedBatchReachesTheCenter() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let center = Center()
        let notifications = Notifications(center: center, app: fixture.app)
        // From nine o'clock on the showcase also has costs that are due.
        let poster = NoticePoster(
            app: fixture.app, post: { if $0.id == Notifications.transferID { notifications.post($0) } }, withdraw: notifications.withdraw
        )
        poster.watch(fixture.bridge) { false }
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        let local = FileManager.default.temporaryDirectory.appending(path: "rokan-notice-tests").path
        #expect(await stores.transfers.download(at: place, rows: rows, to: local).message == nil)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 }
        #expect(fixture.app.mockTransferStep(index: 0, step: .done))
        try await settle(center, 1)
        #expect(center.added == [[Notifications.transferID, L("ui-nav-transfers"), "", L("ui-notice-transfers-done", ["done": "1"])]])
    }

    @Test func openingARoutePerformsItsActions() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let connection = Fixture.Showcase.hosts[0]
        let id = stores.sessions.connect(connection: connection)
        let monitor = stores.monitor
        var posted: [SystemNotice] = []
        var withdrawn: [[String]] = []
        // From nine o'clock on the showcase also has costs that are due.
        let poster = NoticePoster(
            app: fixture.app, post: { if $0.id.hasPrefix("disk-") { posted.append($0) } }, withdraw: { withdrawn.append($0) }
        )
        poster.watch(fixture.bridge) { false }
        monitor.claim(UUID().uuidString, connection: connection)
        try await fixture.waitUntil(seconds: 8) { monitor.host?.filesystems.contains { $0.path == "/data" } == true }
        try await monitor.setLimit(.disk, percent: 50)
        try await fixture.waitUntil(seconds: 8) { !posted.isEmpty }
        #expect(posted.map(\.id) == ["disk-\(connection)"])
        let target = stores.sessions.snapshot.sessions.first { $0.id == id }?.target
        #expect(target == .ssh(connection: connection, name: posted.first?.title ?? ""))
        #expect(withdrawn.isEmpty)
        var raised: [Bool] = []
        func open(_ id: String) -> Bool {
            MonitorNotice.open(id, model: fixture.model, sessions: stores.sessions) { raised.append($0) }
        }
        stores.sessions.openLocal()
        fixture.model.page = .settings
        stores.sessions.error = "old"
        #expect(open(posted[0].id))
        #expect(stores.sessions.error == nil)
        stores.sessions.error = "keep"
        #expect(open(posted[0].id))
        #expect(stores.sessions.error == "keep")
        #expect(fixture.model.page == .terminal && stores.sessions.focusedSession?.id == id)
        #expect(raised == [true, true])
        try await monitor.setLimit(.disk, percent: 90)
        try await fixture.waitUntil(seconds: 8) { !withdrawn.isEmpty }
        #expect(withdrawn == [["disk-\(connection)"]])
        #expect(posted.count == 1)
        fixture.model.page = .settings
        #expect(open(posted[0].id))
        #expect(!open("unknown"))
        #expect(stores.sessions.error == "keep" && raised == [true, true, false] && fixture.model.page == .settings)
    }
}
