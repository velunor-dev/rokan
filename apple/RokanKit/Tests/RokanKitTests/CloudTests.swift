import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct CloudTests {
    private let row = CloudBackup(id: "one", created: 1, device: "Mac Mini", size: 1, needsOldWords: false)

    @Test func restorePasswordSource() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let flow = fixture.model.restore
        var state = flow.snapshot
        state.step = .password
        state.cloudBackup = row
        state.fileName = "temporary.rokanbackup"
        flow.preview(state)
        let source = RestoreSheet(flow: flow).passwordSource
        #expect(source.hint == "ui-cloud-restore-password" && source.value.contains(row.device) && source.value.contains(row.date))
        #expect(!source.value.contains(state.fileName))
    }

    @Test func pausedKeysBanner() async throws {
        let fixture = try await Fixture.make(.showcase, restored: true)
        defer { fixture.model.shutdown() }
        let ai = fixture.model.ai
        await ai.reload()
        #expect(ai.pausedKeyCount == 2)
        let first = try #require(ai.keys.first)
        let validity = try #require(ai.validity[first.id])
        #expect(!validity.active && validity.text == L("ui-cloud-key-paused"))
        await ai.enableKey(first)
        #expect(ai.pausedKeyCount == 1 && ai.validity[first.id]?.active == true)
        await ai.enableKey()
        #expect(ai.pausedKeyCount == 0 && ai.keys.prefix(2).allSatisfy { ai.validity[$0.id]?.active == true })
    }

    @Test func cloudNotificationUsesTheExistingDefaultsKey() async throws {
        final class NoticeApp: RokanCore.App, @unchecked Sendable {
            override func cloudNotice(sent: [String]) -> CloudNoticeChange {
                guard sent == ["previous"] else { return super.cloudNotice(sent: sent) }
                let notice = SystemNotice(id: "rokan-cloud-backup", serial: 1, title: "Backup", subtitle: "", body: "Offline")
                return .post(code: "network", notice: notice)
            }
        }
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let suite = UUID().uuidString
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let key = "cloud.notifiedReason"
        defaults.set(["previous"], forKey: key)
        let center = Center()
        let notices = Notifications(center: center, app: NoticeApp(unsafeFromHandle: fixture.app.uniffiCloneHandle()))
        notices.updateCloud(defaults: defaults)
        try await Fixture.waitUntil { center.added.count == 1 }
        #expect(center.added.first?.last == "Offline")
        #expect(defaults.stringArray(forKey: key) == ["previous", "network"])
        notices.updateCloud(defaults: defaults)
        try await Fixture.waitUntil { center.shown.isEmpty }
        #expect(defaults.object(forKey: key) == nil)
        #expect(center.log.last == "remove \(Notifications.cloudID),\(Notifications.placeholder)")
    }

    @Test(arguments: [false, true]) func failedBrowserOpenReusesTheLinkAndClearsTheCopy(expire: Bool) async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let store = fixture.model.cloud
        #expect(AccountSection.loginID(store.snapshot) == "ui-cloud-login")
        let board = NSPasteboard(name: .init("rokan-cloud-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        let opener = RecordingOpener()
        opener.result = false
        store.open(.login)
        store.beginLogin(opener: opener)
        try await fixture.waitUntil { !store.snapshot.working && store.loginURL != nil }
        #expect(!store.snapshot.showWaitNote && store.snapshot.problem != nil && store.snapshot.loginExpiresAt != nil)
        store.copyLogin(to: SystemPasteboard(name: board.name))
        #expect(board.string(forType: .string) == store.loginURL?.absoluteString)
        opener.result = true
        store.beginLogin(opener: opener)
        #expect(store.snapshot.showWaitNote && store.snapshot.problem == nil)
        #expect(opener.opened.count == 2 && opener.opened.first == opener.opened.last)
        if expire {
            fixture.app.cloud().mockExpireLogin()
            store.expireLogin()
            #expect(store.snapshot.timedOut && !store.snapshot.showWaitNote && store.snapshot.loginExpiresAt == nil)
            #expect(board.string(forType: .string) == nil && store.loginURL == nil)
        }
        store.close()
        #expect(!store.snapshot.timedOut)
        #expect(board.string(forType: .string) == nil && store.loginURL == nil)
    }

    @Test func welcomeOffersCloudRestore() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        #expect(fixture.model.screen == .welcome)
        CloudRestoreButton.open(fixture.model)
        #expect(fixture.model.cloud.snapshot.sheet == .login && fixture.model.cloud.snapshot.restoreAfterLogin)
    }

    @Test func pairingShowsCodeAndOnlyClearsItsOwnAuthorizedCopy() async throws {
        let board = NSPasteboard(name: .init("rokan-cloud-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let store = fixture.model.cloud
        let service = SystemPasteboard(name: board.name)
        store.previewAccount(signedIn: true, failed: false, code: "48219037-K3Q7MZP2XA9DWHTR4LCNBE6VFY")
        let code = try #require(store.pairing)
        #expect(code.number == "4821 9037" && code.key == "K3Q7M-ZP2XA-9DWHT-R4LCN-BE6VF-Y")
        let image = try #require(QRCode.image(for: code.text))
        #expect(CloudRestoreSheet.scan(image) == code.text)
        service.copy("initial")
        store.copyPairing(devicePairing(code: "12345678-stale", ticket: 1, expires: code.expires), to: service)
        #expect(board.string(forType: .string) == "initial")
        store.copyPairing(code, to: service)
        #expect(board.string(forType: .string) == code.text)
        store.close()
        #expect(store.pairing == nil)
        #expect(board.string(forType: .string) == nil, "Closing clears the pairing write")
        store.copyPairing(code, to: service)
        #expect(board.string(forType: .string) == nil)
        store.previewAccount(signedIn: true, failed: false, code: "48219037-K3Q7MZP2XA9DWHTR4LCNBE6VFY")
        let next = try #require(store.pairing)
        store.copyPairing(next, to: service)
        service.copy("later")
        store.close()
        #expect(board.string(forType: .string) == "later")
    }

    @Test func pairingCopyClearsOnExpiryLockAndShutdown() async throws {
        let board = NSPasteboard(name: .init("rokan-cloud-\(UUID().uuidString)"))
        defer { board.releaseGlobally() }
        let fixture = try await Fixture.unlocked(password: "test-password")
        let model = fixture.model
        let store = model.cloud
        func copy() throws -> DevicePairing {
            store.preview(store.snapshot, code: "12345678-example")
            let code = try #require(store.pairing)
            store.copyPairing(code, to: SystemPasteboard(name: board.name))
            #expect(board.string(forType: .string) == code.text)
            return code
        }
        let code = try copy()
        store.expirePairing(code)
        #expect(board.string(forType: .string) == nil)
        _ = try copy()
        await model.lockApp()
        try await fixture.waitUntil { model.lock.locked }
        #expect(board.string(forType: .string) == nil)
        await model.unlock(password: "test-password")
        try await fixture.waitUntil { !model.lock.locked }
        _ = try copy()
        model.shutdown()
        #expect(board.string(forType: .string) == nil)
    }

    @Test func accountPreviewUsesRecentSuccess() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let store = fixture.model.cloud
        let before = UInt64(Date.now.timeIntervalSince1970)
        store.previewAccount(signedIn: true, failed: false)
        let success = try #require(store.snapshot.lastSuccess)
        #expect(success >= before - 180 && success <= UInt64(Date.now.timeIntervalSince1970) - 180)
        store.previewAccount(signedIn: false, failed: false)
        #expect(store.snapshot.lastSuccess == nil)
    }

    @Test func backupLabelFollowsALanguageSwitch() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(Fixture.populated)
            let host = TestStatusHost()
            defer { host.close(); fixture.model.shutdown() }
            let backup = CloudBackup(id: "one", created: 1, device: "Mac", size: 1_500_000, needsOldWords: false)
            host.present(NSHostingView(rootView: CloudBackupLabel(backup: backup).environment(fixture.model.settings)))
            try await fixture.waitUntil { host.texts.contains { $0.contains("1.5 MB") } }
            try await fixture.speaking("ru") {
                try await fixture.waitUntil { host.texts.contains { $0.contains("1,5 MB") } }
            }
        }
    }

    @Test func backupDatesMatchKeyHistory() throws {
        for action in [L("ui-cloud-restore-row"), L("ui-cloud-delete")] {
            let label = row.actionLabel(action)
            #expect(label.contains(action) && label.contains(row.device) && label.contains(row.date))
        }
        let calendar = Calendar.current
        let today = Date.now
        let month = calendar.component(.month, from: today) == 12 ? 1 : 12
        let date = try #require(calendar.date(from: DateComponents(
            year: calendar.component(.year, from: today), month: month, day: 14, hour: 9, minute: 31
        )))
        func label(_ date: Date) -> String {
            CloudBackup(id: "one", created: UInt64(date.timeIntervalSince1970), device: "Mac", size: 1, needsOldWords: false).date
        }
        #expect(label(date) == (month == 12 ? "12-14 09:31" : "01-14 09:31"))
        let yesterday = try #require(calendar.date(byAdding: .day, value: -1, to: today))
        #expect(label(today) == L("time-today", ["time": ActivityRow.clock(Int64(today.timeIntervalSince1970))]))
        #expect(label(yesterday) == L("time-yesterday", ["time": ActivityRow.clock(Int64(yesterday.timeIntervalSince1970))]))
        var backup = CloudBackup(id: "one", created: 1, device: "Mac", size: 1, needsOldWords: true)
        #expect(backup.badge == L("ui-cloud-old-key"))
        backup.needsOldWords = false
        #expect(backup.badge == nil)
    }
}
