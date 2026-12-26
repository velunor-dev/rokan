// Hosted backup and restore tests use temporary files, panel doubles and a substitute quit action
// so the pending restore page cannot terminate the test host.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
import Testing

@MainActor private final class Quits {
    var count = 0
}

@MainActor @Suite(.serialized) struct BackupHostTests {
    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let delegate: AppDelegate
        let window: NSWindow
        let directory: URL
        let words: String
        let quits: Quits

        var model: AppModel { fixture.model }
        var exported: URL { directory.appending(path: "exported.rokanbackup") }

        static func make(_ scenario: MockScenario, otherRoot: Bool, restored: Bool = false) async throws -> Scene {
            _ = Keeper.window
            let directory = FileManager.default.temporaryDirectory.appending(path: "rokan-backup-host-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
            let backup = mockBackup(otherRoot: otherRoot)
            let file = directory.appending(path: "backup.rokanbackup")
            try backup.bytes.write(to: file)
            let fixture = try await Fixture.make(scenario, restored: restored)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            let quits = Quits()
            delegate.present(
                fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, picker: PickerDouble(file.path),
                paths: PathDouble(directory.appending(path: "exported.rokanbackup").path), quit: { quits.count += 1 }
            )
            AX.enable(true)
            let window = try #require(delegate.windowController?.window)
            window.setContentSize(NSSize(width: 1500, height: 800))
            return Scene(fixture: fixture, delegate: delegate, window: window, directory: directory, words: backup.words, quits: quits)
        }

        func close() {
            window.endSheets()
            window.close()
            AX.enable(false)
            try? FileManager.default.removeItem(at: directory)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }

        func press(_ id: String, in target: NSWindow? = nil) async throws {
            let target = target ?? window
            try await until { AX.find(id, in: target) != nil }
            AX.press(try #require(AX.find(id, in: target)))
        }

        func backupSettings() async throws {
            try await until { model.screen == .shell }
            model.page = .settings
            try await press("settings-backup")
            try await until { AX.find("security-backup-restore", in: window) != nil }
        }

        func sheet() async throws -> NSWindow {
            try await until { window.attachedSheet != nil }
            return try #require(window.attachedSheet)
        }

        func typeWords(in sheet: NSWindow) async throws {
            let field = { () -> NSTextField? in
                sheet.contentView?.layoutSubtreeIfNeeded()
                var stack = [sheet.contentView].compactMap { $0 }
                while let view = stack.popLast() {
                    if let field = view as? NSTextField, !(field is NSSecureTextField), field.isEditable { return field }
                    stack += view.subviews
                }
                return nil
            }
            try await until { field() != nil }
            let words = try #require(field())
            _ = sheet.makeFirstResponder(words)
            try await until { (sheet.firstResponder as? NSTextView)?.delegate === words }
            let editor = try #require(sheet.firstResponder as? NSTextView)
            editor.insertText(self.words, replacementRange: NSRange(location: NSNotFound, length: 0))
        }

        func texts(in sheet: NSWindow) -> [String] {
            AX.all(in: sheet).flatMap { [AX.name($0), AX.value($0)] }
        }
    }

    @Test(arguments: [true, false]) func previewShowsCountsAndComparison(current: Bool) async throws {
        let s = try await Scene.make(current ? Fixture.populated : .firstRun, otherRoot: false)
        defer { s.close() }
        if current { try await s.backupSettings() }
        else { try await s.until { s.model.screen == .welcome } }
        var snapshot = s.model.cloud.snapshot
        snapshot.signedIn = "test@example.invalid"
        s.model.cloud.preview(snapshot)
        s.model.restore.previewCloud(current: current)
        let sheet = try await s.sheet()
        try await s.until { AX.find("restore-preview", in: sheet) != nil }
        let texts = s.texts(in: sheet)
        #expect(texts.contains(L("ui-cloud-in-backup")))
        #expect(texts.contains(L("ui-cloud-on-mac")) == current)
        #expect(texts.contains("12") && texts.contains("9") == current)
        let preview = try #require(s.model.restore.snapshot.preview)
        #expect(preview.changed.contains(.hosts) == current)
        #expect(!preview.changed.contains(.keys))
        if current {
            try await s.press("restore-preview", in: sheet)
            try await s.until { AX.find("restore-confirm", in: sheet) != nil }
            #expect(s.texts(in: sheet).contains(L("ui-cloud-restart-account")))
        } else {
            #expect(texts.contains(L("ui-cloud-restart")))
            #expect(!texts.contains(L("ui-cloud-replace")))
        }
        try await s.press("restore-cancel", in: sheet)
    }

    @Test func bannerHidesAfterSevenDays() async throws {
        let s = try await Scene.make(Fixture.populated, otherRoot: false, restored: true)
        defer { s.close() }
        let app = try #require(s.fixture.app as? RestoreApp)
        let now = UInt64(Date.now.timeIntervalSince1970)
        var record = RestoreRecord(device: "Origin", created: now, at: now - 7 * 86400 - 1, undo: "sample")
        app.record.withLock { [record] in $0 = record }
        try await s.backupSettings()
        try await s.press("settings-account")
        try await s.until { AX.find("cloud-account-action", in: s.window) != nil }
        #expect(AX.find("restore-dismiss", in: s.window) == nil)
        try await s.backupSettings()
        record.at = now
        app.record.withLock { [record] in $0 = record }
        try await s.press("settings-account")
        try await s.press("restore-dismiss")
        try await s.until { AX.find("restore-dismiss", in: s.window) == nil && app.restoreRecord() == nil }
    }

    @Test func pausedKeysBanner() async throws {
        let s = try await Scene.make(.showcase, otherRoot: false, restored: true)
        defer { s.close() }
        try await s.backupSettings()
        try await s.press("settings-ai")
        let text = L("ui-cloud-keys-paused", ["n": "2"])
        try await s.until { s.texts(in: s.window).contains(text) }
        let first = try #require(s.model.ai.keys.first)
        #expect(AX.find("ai-enable-\(first.id)", in: s.window) != nil)
        try await s.press("settings-ai-open")
        try await s.until { s.model.page == .ai && s.texts(in: s.window).contains(text) }
        try await s.press("ai-enable-all")
        try await s.until { !s.texts(in: s.window).contains(text) && s.model.ai.pausedKeyCount == 0 }
    }

    @Test func exportFromBackupSettings() async throws {
        let s = try await Scene.make(Fixture.populated, otherRoot: false)
        defer { s.close() }
        try await s.backupSettings()
        try await s.press("security-backup-export")
        let sheet = try await s.sheet()
        try await s.until { AX.find("backup-export-confirm", in: sheet) != nil }
        #expect(s.texts(in: sheet).contains(L("ui-backup-export-note")))
        #expect(AX.find("backup-export-password", in: sheet) == nil)
        try await s.press("backup-export-confirm", in: sheet)
        try await s.until { AX.find("backup-export-done", in: sheet) != nil }
        #expect(try Data(contentsOf: s.exported).prefix(8) == Data("ROKANBAK".utf8))
        #expect(s.fixture.app.mockCalls(call: MockCall.exportBackup) == 1)
        try await s.press("backup-export-close", in: sheet)
        try await s.until { s.window.attachedSheet == nil }
    }

    @Test func restoreFromWelcomeAsksToQuit() async throws {
        let s = try await Scene.make(.firstRun, otherRoot: true)
        defer { s.close() }
        try await s.until { s.model.screen == .welcome }
        try await s.press("welcome-restore")
        let sheet = try await s.sheet()
        try await s.until { s.model.restore.snapshot.step == .words }
        try await s.typeWords(in: sheet)
        try await s.press("restore-continue", in: sheet)
        try await s.until { AX.find("restore-confirm", in: sheet) != nil }
        #expect(s.texts(in: sheet).contains(L("ui-backup-restore-no-password")))
        guard case .confirm(let time, _, _) = s.model.restore.snapshot.step else { Issue.record("Expected backup confirmation"); return }
        #expect(s.texts(in: sheet).contains(L("ui-backup-created", ["time": time])))
        try await s.press("restore-confirm", in: sheet)
        try await s.until { s.model.screen == .restorePending && s.window.attachedSheet == nil }
        #expect(AX.find("welcome-title", in: s.window) == nil)
        #expect(s.quits.count == 0)
        try await s.press("restore-quit")
        #expect(s.quits.count == 1)
    }

    @Test func restoreFromRootMissingShowsThePendingPage() async throws {
        let s = try await Scene.make(.rootMissing, otherRoot: false)
        defer { s.close() }
        guard case .problem(.rootMissing) = s.model.screen else {
            Issue.record("screen is \(s.model.screen)")
            return
        }
        try await s.press("boot-restore")
        let sheet = try await s.sheet()
        try await s.until { s.model.restore.snapshot.step == .words }
        try await s.typeWords(in: sheet)
        try await s.press("restore-continue", in: sheet)
        try await s.until { AX.find("restore-confirm", in: sheet) != nil }
        #expect(s.texts(in: sheet).contains(L("ui-backup-restore-no-password")))
        try await s.press("restore-confirm", in: sheet)
        try await s.until { s.model.screen == .restorePending && AX.find("restore-pending-title", in: s.window) != nil }
        #expect(AX.find("boot-message", in: s.window) == nil && AX.find("restore-cancel-pending", in: s.window) != nil)
        #expect(s.fixture.app.mockCalls(call: MockCall.stageRestore) == 1)
    }

    @Test func cancelOnThePendingPageReturns() async throws {
        let s = try await Scene.make(Fixture.populated, otherRoot: false)
        defer { s.close() }
        try await s.backupSettings()
        try await s.press("security-backup-restore")
        let sheet = try await s.sheet()
        try await s.press("restore-confirm", in: sheet)
        try await s.until { s.model.screen == .restorePending && s.window.attachedSheet == nil }
        try await s.press("restore-cancel-pending")
        try await s.until { s.model.screen == .shell && AX.find("security-backup-restore", in: s.window) != nil }
        #expect(s.model.page == .settings && s.quits.count == 0)
        #expect(s.fixture.app.mockCalls(call: MockCall.cancelRestore) == 1)
    }
}
