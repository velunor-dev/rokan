// Tests the overview activity panel using log notifications from mock SSH attempts.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct ActivityTests {
    private func failConnection(_ fixture: Fixture, _ stores: Stores) async throws {
        fixture.app.mockFailNext(call: MockCall.openSshTerminal)
        let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await fixture.waitUntil { stores.activity.snapshot.entries.contains { $0.session == session && $0.alert } }
    }

    @Test func overviewOffersActivityPanelWithLatestAndUnread() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let dock = DockModel(page: "overview", panels: s.panels(.overview), settings: s.settings, window: s.window)
        let panel = try #require(dock.active(in: .bottom))
        #expect(panel.id == "overview-bottom" && panel.title == "Activity & Transfers")
        #expect(panel.summary == nil)
        await dock.toggle(.bottom)
        try await failConnection(s.fixture, s.stores)
        s.stores.activity.setAlertsOnly(true)
        let session = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        try await s.until { s.stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected }
        let latest = try #require(s.fixture.app.activity().state().latest?.text)
        #expect(!s.stores.activity.snapshot.entries.contains { $0.text == latest })
        try await s.until {
            guard let summary = AX.find("dock-bottom-summary", in: s.frame), let tab = AX.find("dock-tab-overview-bottom", in: s.frame) else { return false }
            return [AX.name(summary), AX.value(summary)].contains(latest) && AX.value(tab) == "1"
        }
    }

    @Test func filterToggleSwitchesToAlertsOnly() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        try await failConnection(s.fixture, s.stores)
        let session = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        try await s.until { s.stores.activity.snapshot.entries.first?.session == session }
        let entries = s.stores.activity.snapshot.entries
        try #require(entries.map(\.kind) == [.connected, .failed])
        let entry = try #require(s.stores.activity.snapshot.entries.last)
        let time = ActivityRow.clock(entry.at)
        try await s.until {
            AX.all(in: s.frame).contains { element in
                [AX.name(element), AX.value(element)].contains { $0.contains(entry.text) && $0.contains(time) && $0.contains(entry.detail) }
            }
        }
        AX.press(try #require(AX.find("activity-alerts-only", in: s.frame)))
        try await s.until { s.stores.activity.snapshot.alertsOnly && s.stores.activity.snapshot.entries == [entries[1]] }
        AX.press(try #require(AX.find("activity-all", in: s.frame)))
        try await s.until { !s.stores.activity.snapshot.alertsOnly && s.stores.activity.snapshot.entries == entries }
    }

    @Test func aBellOpensItsSession() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        let first = s.stores.sessions.openLocal()
        let second = s.stores.sessions.openLocal()
        try await s.until { s.stores.sessions.focusedSession?.id == second }
        #expect(s.fixture.app.mockFeed(session: first, bytes: Data("\u{1b}]2;build\u{07}\u{07}".utf8)))
        try await s.until { s.stores.activity.snapshot.latest?.kind == .bell }
        let entry = try #require(s.stores.activity.snapshot.latest)
        #expect(ActivityRow(entry: entry).text(s.stores.sessions.snapshot.sessions).contains("build"))
        let id = "activity-session-\(entry.id)"
        try await s.until { AX.find(id, in: s.frame) != nil }
        AX.press(try #require(AX.find(id, in: s.frame)))
        try await s.until { s.fixture.model.page == .terminal && s.stores.sessions.focusedSession?.id == first }
    }

    @Test func visibleSelectedPanelMarksSeen() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let dock = DockModel(page: "overview", panels: s.panels(.overview), settings: s.settings, window: s.window)
        let unread = { s.fixture.app.activity().state().unreadAlerts }
        func alertWhileHidden(_ count: Int = 1) async throws {
            try await failConnection(s.fixture, s.stores)
            #expect(unread() == count, "Hidden activity should retain alerts")
        }
        s.window.visible = false
        try await alertWhileHidden()
        s.window.visible = true
        try await s.until { unread() == 0 }
        try await failConnection(s.fixture, s.stores)
        try await s.until { unread() == 0 }

        await dock.toggle(.bottom)
        try await alertWhileHidden()
        s.frame.setContentSize(NSSize(width: 1400, height: 180))
        await dock.toggle(.bottom)
        try await s.until { unread() == 0 }
        await dock.toggle(.bottom)
        try await s.until { s.window.dockAuto["overview"]?.contains(.bottom) == true }
        try await alertWhileHidden()
        s.frame.setContentSize(NSSize(width: 1400, height: 700))
        try await s.until { unread() == 0 }

        await dock.move("overview-bottom", to: .leading)
        await dock.select("hosts")
        try await alertWhileHidden()
        s.fixture.model.page = .forwards
        await dock.select("overview-bottom")
        try await alertWhileHidden(2)
        s.fixture.model.page = .overview
        try await s.until { unread() == 0 }

        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        s.window.visible = false
        try await failConnection(s.fixture, s.stores)
        await s.fixture.model.lockApp()
        try await s.until { s.fixture.model.lock.locked && s.stores.activity.snapshot.entries.isEmpty }
        s.window.visible = true
        s.hosting.layoutSubtreeIfNeeded()
        #expect(unread() == 1)
        await s.fixture.model.unlock(password: "pw")
        try await s.until { unread() == 0 }
    }

    @Test func lockedClearsCacheAndUnlockRefreshes() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        try await failConnection(fixture, stores)
        let before = stores.activity.snapshot
        #expect(before.latest != nil)
        fixture.lockUnseen()
        stores.activity.seen()
        try await fixture.waitUntil { fixture.model.lock.locked && stores.activity.snapshot.entries.isEmpty }
        #expect(stores.activity.snapshot.latest == nil && stores.activity.snapshot.unreadAlerts == 1)
        await fixture.model.unlock(password: "pw")
        try await fixture.waitUntil { !fixture.model.lock.locked && stores.activity.snapshot == before }
    }
}
