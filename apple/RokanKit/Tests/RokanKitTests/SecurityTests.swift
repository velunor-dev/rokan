// Tests password and recovery flows, lock cancellation and master key changes using mock storage and dialog doubles.
// See SecurityHostTests for keyboard and accessibility checks on the presented sheets.
import AppKit
import CoreImage
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing

@MainActor struct SecurityTests {
    private let password = "test-password"

    @Test func recoveryKeyDescriptionsHideBothFields() {
        let key = RecoveryKey(words: "placeholder-words", rootId: "placeholder-id")
        var output = ""
        dump(key, to: &output)
        for text in [String(describing: key), String(reflecting: key), output] {
            #expect(!text.contains(key.words))
            #expect(!text.contains(key.rootId))
        }
        #expect(Mirror(reflecting: key).children.isEmpty)
    }

    @Test func thePasswordSheetsCheckBeforeSending() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        let security = SecurityModel(app: model, saver: SaverDouble())
        #expect(SecurityModel.buttons(model.lock) == [.set])

        security.open(.set)
        await security.submit()
        #expect(security.problem == L("ui-security-password-empty"))
        security.newPassword.value = "one"
        security.repeated.value = "two"
        await security.submit()
        #expect(security.problem == L("ui-lock-password-mismatch"))
        #expect(security.newPassword.value.isEmpty && security.repeated.value.isEmpty)
        #expect(app.mockCalls(call: MockCall.setPassword) == 0)

        #expect(app.mockHold(call: MockCall.setPassword))
        security.newPassword.value = password
        security.repeated.value = password
        let submitting = Task { await security.submit() }
        try await fixture.waitUntil { security.pending }
        #expect([security.current, security.newPassword, security.repeated].allSatisfy { $0.value.isEmpty })
        #expect(app.mockRelease(call: MockCall.setPassword))
        await submitting.value
        #expect(security.sheet == nil && security.problem == nil)
        try await fixture.waitUntil { model.lock.password }
        #expect(!model.lock.locked)
        #expect(SecurityModel.buttons(model.lock) == [.change, .remove])

        security.open(.change)
        security.current.value = "wrong"
        security.newPassword.value = "new"
        security.repeated.value = "new"
        await security.submit()
        #expect(security.sheet == .change)
        #expect(security.problem?.isEmpty == false)
        #expect(![L("ui-security-password-empty"), L("ui-lock-password-mismatch")].contains(security.problem))
        #expect([security.current, security.newPassword, security.repeated].allSatisfy { $0.value.isEmpty })
        security.current.value = password
        security.newPassword.value = "new"
        security.repeated.value = "new"
        await security.submit()
        #expect(security.sheet == nil)

        security.open(.remove)
        await security.submit()
        #expect(security.problem == L("ui-security-password-empty"))
        #expect(app.mockCalls(call: MockCall.removePassword) == 0)
        security.current.value = "new"
        await security.submit()
        #expect(security.sheet == nil)
        try await fixture.waitUntil { !model.lock.password }
    }

    @Test func theSetSheetLeadsToTheRecoveryKey() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let security = SecurityModel(app: fixture.model, saver: SaverDouble())
        security.open(.set)
        security.newPassword.value = "typed"
        security.open(.recovery)
        #expect(security.sheet == .recovery && security.newPassword.value.isEmpty)
        try await fixture.waitUntil { security.recovery.key != nil }
        #expect(security.recovery.words.count == 24)
    }

    @Test func anUnknownPasswordShowsOnlyTheNote() {
        let unknown = LockView(
            locked: false, password: false, passwordUnknown: true, passwordOnly: false, passwordNote: "note", unlocking: false,
            waiting: false, error: nil
        )
        #expect(SecurityModel.buttons(unknown).isEmpty)
        #expect(SecurityModel.note(unknown) == "note")
        #expect(!SecurityModel.canShowRecovery(unknown))
        var known = unknown
        known.passwordUnknown = false
        known.passwordNote = nil
        #expect(SecurityModel.note(known) == nil)
        #expect(SecurityModel.canShowRecovery(known))
    }

    @Test func lockMomentsNeedAPassword() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        let moments = { LockMoments(settings: model.settings, lock: model.lock, idle: PickStatus(), sleep: PickStatus()) }
        #expect(!moments().enabled)
        #expect(moments().hintID == "ui-security-set-password-first")
        #expect(moments().choices.map(\.identifier) == [0, 1, 5, 15, 30, 60].map { "settings-lock-idle-\($0)" })
        #expect(moments().choices.first?.title == L("ui-security-idle-never"))
        #expect(moments().choices.last?.title == labelCount(id: "ui-security-idle-minutes-n", n: 60))
        #expect(moments().selected == "0")

        try await model.setPassword(current: nil, newPassword: password)
        try await fixture.waitUntil { model.lock.password }
        let set = moments()
        #expect(set.enabled && set.hintID == nil)
        await set.pick("15").value
        #expect(model.settings.snapshot.lockIdleMinutes == 15)
        #expect(moments().selected == "15")
        #expect(set.idle.error == nil)
        await set.setSleep(false).value
        #expect(!model.settings.snapshot.lockOnSleep)
        #expect(set.sleep.error == nil)
    }

    @Test func theRecoveryKeyNeedsThePassword() async throws {
        let fixture = try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let app = fixture.app
        let security = SecurityModel(app: fixture.model, saver: SaverDouble())
        let recovery = security.recovery
        security.open(.recovery)
        #expect(recovery.needsPassword)
        await recovery.reveal()
        try await Task.sleep(for: .milliseconds(50))
        #expect(app.mockCalls(call: MockCall.recoveryWords) == 0)
        recovery.password.value = "wrong"
        await recovery.reveal()
        #expect(recovery.key == nil && recovery.error(.reveal)?.isEmpty == false)
        #expect(recovery.password.value.isEmpty)
        recovery.password.value = password
        await recovery.reveal()
        #expect(recovery.error(.reveal) == nil)
        #expect(recovery.words == mockRecoveryWords().split(separator: " ").map(String.init))
        #expect(RecoveryKeyModel.columns(24) == [Array(1...6), Array(7...12), Array(13...18), Array(19...24)])
    }

    @Test func savingAndRecordingTheRecoveryKey() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        let saver = SaverDouble()
        let security = SecurityModel(app: model, saver: saver)
        let recovery = security.recovery
        #expect(!model.settings.snapshot.recoverySaved)
        #expect(SecurityModel.recoveryStatus(model.settings.snapshot.recoverySaved) == "ui-security-recovery-unsaved")
        security.open(.recovery)
        try await fixture.waitUntil { recovery.key != nil }

        await recovery.save()
        #expect(saver.saved.map(\.name) == ["Rokan Recovery Key.txt"])
        #expect(saver.saved.map(\.text) == [mockRecoveryWords() + "\n"])
        #expect(recovery.files == 1 && recovery.error(.save) == nil)
        saver.failing = true
        await recovery.save()
        #expect(recovery.files == 1 && recovery.error(.save)?.isEmpty == false)

        app.mockFailNext(call: MockCall.saveSettings)
        await security.markSaved()
        #expect(security.sheet == .recovery && recovery.error(.saved)?.isEmpty == false)
        #expect(!model.settings.snapshot.recoverySaved)
        await security.markSaved()
        #expect(security.sheet == nil && recovery.key == nil)
        #expect(model.settings.snapshot.recoverySaved)
        #expect(SecurityModel.recoveryStatus(true) == "ui-security-recovery-saved")
    }

    @Test func closingOrLockingDropsTheWords() async throws {
        let fixture = try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        let saver = SaverDouble()
        let security = SecurityModel(app: model, saver: saver)
        let recovery = security.recovery
        let reveal = {
            security.open(.recovery)
            recovery.password.value = password
            await recovery.reveal()
            #expect(recovery.key != nil)
        }
        await reveal()
        security.cancel()
        #expect(recovery.key == nil && recovery.words.isEmpty && security.sheet == nil)

        await reveal()
        saver.hold()
        let saving = Task { await recovery.save() }
        try await fixture.waitUntil { saver.saved.count == 1 }
        await model.lockApp()
        try await fixture.waitUntil { recovery.key == nil }
        #expect(recovery.words.isEmpty && recovery.password.value.isEmpty)
        saver.release()
        await saving.value
        #expect(recovery.files == 0 && recovery.pending == nil && recovery.failure == nil)
    }

    @Test func aSheetAnsweringAcrossALockIsCancelled() async {
        let sheet = NSWindow()
        #expect(await ModalSheets.run(sheet) { .OK } == .OK)
        let answer = await ModalSheets.run(sheet) {
            ModalSheets.cancelAll()
            return .OK
        }
        #expect(answer == .cancel)
    }

    @Test func theQRCodeIsMadeOnceInWholeModules() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let security = SecurityModel(app: fixture.model, saver: SaverDouble())
        let recovery = security.recovery
        security.open(.recovery)
        try await fixture.waitUntil { recovery.key != nil }
        let image = try #require(recovery.qr)
        #expect(recovery.qr === image)
        let modules = CGFloat(image.width) / QRCode.scale
        #expect(modules == modules.rounded() && CGFloat(image.width) == modules * QRCode.scale)
        for target in [CGFloat(10), 168, 200, 230.5] {
            let side = QRCode.side(image, fitting: target)
            let perModule = side / modules
            #expect(perModule == perModule.rounded() && perModule >= 1, "\(target)")
            #expect(side <= max(target, modules), "\(target)")
            #expect(side + modules > target || target < modules, "\(target)")
        }
        security.cancel()
        #expect(recovery.qr == nil)
    }

    @Test func theQRCodeDecodesToTheWords() throws {
        let words = mockRecoveryWords()
        let image = try #require(QRCode.image(for: words))
        let detector = try #require(
            CIDetector(ofType: CIDetectorTypeQRCode, context: nil, options: [CIDetectorAccuracy: CIDetectorAccuracyHigh])
        )
        let features = detector.features(in: CIImage(cgImage: image)).compactMap { $0 as? CIQRCodeFeature }
        #expect(features.map(\.messageString) == [words])
    }

    @Test func readFromFileFillsTheRecoveryFields() async throws {
        let words = mockRecoveryWords()
        let file = FileManager.default.temporaryDirectory.appending(path: "rokan-recovery-\(UUID().uuidString).txt")
        try Data((words + "\n").utf8).write(to: file)
        defer { try? FileManager.default.removeItem(at: file) }
        let picker = PickerDouble(file.path)

        let locked = try await Fixture.make(.locked)
        defer { locked.model.shutdown() }
        let page = LockModel()
        page.show(forgot: true)
        await RecoveryWordsField.readFile(into: page.words, picker: picker, model: locked.model).value
        #expect(page.words.value == words)

        let missing = try await Fixture.make(.rootMissingRecoverable)
        defer { missing.model.shutdown() }
        let form = RecoveryForm()
        await RecoveryWordsField.readFile(into: form.words, picker: picker, model: missing.model).value
        #expect(form.words.value == words)
    }
}

@MainActor struct RootChangeTests {
    @Test func rootChangeShowsWordsThenSwitchesOnSaved() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        await fixture.model.unlock(password: "test-password")
        try await fixture.waitUntil { !fixture.model.lock.locked }
        let recording = RecordingKeys(fixture.app.keys())
        let store = KeysStore(keys: recording, bridge: fixture.bridge)
        let recovery = RecoveryKeyModel(app: fixture.model, saver: SaverDouble())
        recovery.open(changeRoot: store)
        #expect(recovery.words.isEmpty)
        recovery.password.value = "wrong"
        await recovery.reveal()
        #expect(recovery.words.isEmpty && recovery.password.value.isEmpty)
        #expect(recovery.error(.reveal) != nil)
        recovery.password.value = "test-password"
        await recovery.reveal()
        #expect(recovery.words.count == 24)
        #expect(recording.rootCalls.isEmpty)
        recovery.confirmRoot()
        try await fixture.waitUntil { !recovery.confirmingRoot }
        #expect(recovery.rootOutcome == .complete)
        #expect(recording.rootCalls == ["changeRootConfirm"])
        #expect(fixture.app.mockCalls(call: MockCall.changeRoot) == 1)
        #expect(fixture.app.settings().state().recoverySaved)
        recovery.close()
        #expect(recording.rootCalls == ["changeRootConfirm"])
    }

    @Test func rootChangeMarkFailureRetriesOnlyTheMark() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let app = fixture.app
        let recording = RecordingKeys(app.keys())
        let store = KeysStore(keys: recording, bridge: fixture.bridge)
        let recovery = RecoveryKeyModel(app: fixture.model, saver: SaverDouble())
        recovery.open(changeRoot: store)
        try await fixture.waitUntil { recovery.key != nil }
        let id = try #require(recovery.key?.rootId)
        let saves = app.mockCalls(call: MockCall.saveSettings)
        app.mockFailNext(call: MockCall.saveSettings)
        recovery.confirmRoot()
        try await fixture.waitUntil { !recovery.confirmingRoot }
        #expect(recovery.rootOutcome == .markFailed(rootId: id))
        #expect(!recovery.changingRoot)
        #expect(recovery.key == nil && recovery.qr == nil)
        #expect(recovery.error(.saved) == nil)
        #expect(try await app.recoveryWords(password: nil).rootId == id)
        #expect(!app.settings().state().recoverySaved)
        #expect(app.mockCalls(call: MockCall.saveSettings) == saves + 1)
        app.mockFailNext(call: MockCall.saveSettings)
        #expect(await !recovery.markSaved())
        #expect(recovery.rootOutcome == .markFailed(rootId: id))
        #expect(recovery.error(.saved) != nil)
        #expect(await recovery.markSaved())
        #expect(recovery.rootOutcome == .complete)
        #expect(app.settings().state().recoverySaved)
        #expect(app.mockCalls(call: MockCall.saveSettings) == saves + 3)
        #expect(app.mockCalls(call: MockCall.changeRoot) == 1)
        #expect(recording.rootCalls == ["changeRootConfirm"])
    }

    @Test func rootChangeCloseDuringConfirmationKeepsResult() async throws {
        for fail in [false, true] {
            let fixture = try await Fixture.make(.firstRun)
            defer { fixture.model.shutdown() }
            let app = fixture.app
            let recording = RecordingKeys(app.keys())
            let store = KeysStore(keys: recording, bridge: fixture.bridge)
            let recovery = RecoveryKeyModel(app: fixture.model, saver: SaverDouble())
            recovery.open(changeRoot: store)
            try await fixture.waitUntil { recovery.key != nil }
            if fail { app.mockFailNext(call: MockCall.changeRoot) }
            #expect(app.mockHold(call: MockCall.changeRoot))
            defer { _ = app.mockRelease(call: MockCall.changeRoot) }
            recovery.confirmRoot()
            #expect(recovery.confirmingRoot)
            try await fixture.waitUntil { app.mockCalls(call: MockCall.changeRoot) == 1 }
            recovery.close()
            #expect(recovery.pending == .saved)
            #expect(recording.rootCalls == ["changeRootConfirm"])
            #expect(app.mockRelease(call: MockCall.changeRoot))
            try await fixture.waitUntil { !recovery.confirmingRoot }
            #expect(recovery.rootOutcome == (fail ? nil : .complete))
            #expect((recovery.error(.saved) != nil) == fail)
            #expect(recovery.pending == nil)
            recovery.close()
            #expect(recording.rootCalls == (fail ? ["changeRootConfirm", "changeRootCancel"] : ["changeRootConfirm"]))
        }
    }

    @Test func rootChangeCloseCancels() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let recording = RecordingKeys(fixture.app.keys())
        let store = KeysStore(keys: recording, bridge: fixture.bridge)
        let recovery = RecoveryKeyModel(app: fixture.model, saver: SaverDouble())
        recovery.open(changeRoot: store)
        try await fixture.waitUntil { recovery.words.count == 24 }
        recovery.close()
        #expect(recording.rootCalls == ["changeRootCancel"])
        #expect(recovery.key == nil && recovery.qr == nil)
        await #expect(throws: AppError.self) { try await fixture.app.keys().changeRootConfirm() }
    }

    @Test func bothLanguagesDescribeTheScopeAndCancellation() async {
        await #expect(processExitsWith: .success) { @MainActor in
            for language in ["en", "zh-Hans"] {
                let fixture = try await Fixture.make(.firstRun, locale: language)
                defer { fixture.model.shutdown() }
                let note = L("ui-root-change-note")
                #expect(note.contains("24"))
                #expect(note.contains(language == "en" ? "earlier backups" : "旧备份"))
                #expect(note.contains(language == "en" ? "before you confirm" : "确认前"))
                #expect(L("ui-root-change-progress").contains(language == "en" ? "Changing" : "正在更换"))
                #expect(L("ui-root-change-mark-failed").contains(language == "en" ? "is active" : "已生效"))
                #expect(L("ui-root-change-export") == (language == "en" ? "Export New Backup…" : "导出新备份…"))
            }
        }
    }

    @Test func startRequiresAPasswordOnlyForPasswordProtection() async throws {
        for scenario in [Fixture.populated, MockScenario.locked] {
            let fixture = try await Fixture.make(scenario)
            defer { fixture.model.shutdown() }
            let keys = fixture.app.keys()
            if fixture.model.lock.password {
                await fixture.model.unlock(password: "test-password")
                try await fixture.waitUntil { !fixture.model.lock.locked }
                await #expect(throws: AppError.self) { _ = try await keys.changeRootStart(password: nil) }
                _ = try await keys.changeRootStart(password: "test-password")
            } else {
                _ = try await keys.changeRootStart(password: nil)
            }
            keys.changeRootCancel()
        }
    }

    @Test func lockingDropsWordsAndRequiresFreshWords() async throws {
        let (fixture, stores) = try await Fixture.stores(.locked)
        defer { fixture.model.shutdown() }
        await fixture.model.unlock(password: "test-password")
        try await fixture.waitUntil { !fixture.model.lock.locked }
        let saver = SaverDouble()
        let recovery = RecoveryKeyModel(app: fixture.model, saver: saver)
        recovery.open(changeRoot: stores.keys)
        recovery.password.value = "test-password"
        await recovery.reveal()
        let first = try #require(recovery.key).rootId
        await recovery.save()
        #expect(saver.saved.count == 1)
        await fixture.model.lockApp()
        try await fixture.waitUntil { recovery.key == nil }
        await fixture.model.unlock(password: "test-password")
        try await fixture.waitUntil { !fixture.model.lock.locked }
        await #expect(throws: AppError.self) { try await fixture.app.keys().changeRootConfirm() }
        recovery.open(changeRoot: stores.keys)
        recovery.password.value = "test-password"
        await recovery.reveal()
        let next = try #require(recovery.key).rootId
        #expect(next != first)
        recovery.close()
    }
}
