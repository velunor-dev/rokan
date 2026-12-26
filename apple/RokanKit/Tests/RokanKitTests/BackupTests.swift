// Mock backup export and restore tests cover credentials, stale checks and lock cancellation.
// Keep backup files in temporary storage. BackupHostTests covers presented sheets and quitting.
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing
import UniformTypeIdentifiers

@MainActor final class ReaderDouble {
    private var waiting: CheckedContinuation<String?, Never>?
    var reading: Bool { waiting != nil }

    func read(_ path: String) async -> String? {
        await withCheckedContinuation { waiting = $0 }
    }

    func complete(_ text: String) {
        waiting?.resume(returning: text)
        waiting = nil
    }
}

@MainActor @Suite(.serialized) final class BackupTests {
    private let password = "test-password"
    private let dir = FileManager.default.temporaryDirectory.appending(path: "rokan-backup-\(UUID().uuidString)")

    init() throws { try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true) }
    isolated deinit { try? FileManager.default.removeItem(at: dir) }

    private func backup(otherRoot: Bool) throws -> (path: String, words: String) {
        let backup = mockBackup(otherRoot: otherRoot)
        let file = dir.appending(path: "\(otherRoot ? "other" : "same").rokanbackup")
        try backup.bytes.write(to: file)
        return (file.path, backup.words)
    }

    @Test(arguments: [(true, false), (false, false), (true, true)])
    func exportRequiresAnUnlockedVaultAndConfiguredPassword(protected: Bool, lock: Bool) async throws {
        let fixture = protected ? try await Fixture.unlocked(password: password) : try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let app = fixture.app
        let file = dir.appending(path: "out.rokanbackup")
        let security = SecurityModel(app: fixture.model, saver: SaverDouble())
        let export = security.export
        let paths = PathDouble(file.path)
        security.open(.export)
        #expect(security.sheet == .export && export.needsPassword == protected)
        if lock {
            export.password.value = password
            paths.hold()
            let exporting = Task { await export.export(to: paths) }
            try await fixture.waitUntil { paths.asked.count == 1 }
            await fixture.model.lockApp()
            try await fixture.waitUntil { fixture.model.lock.locked }
            paths.release()
            await exporting.value
            #expect(fixture.app.mockCalls(call: MockCall.exportBackup) == 0)
            #expect(export.exported == nil && export.problem == nil && !export.pending)
            return
        }

        if protected {
            await export.export(to: paths)
            #expect(export.problem == L("ui-security-password-empty"))
            #expect(paths.asked.isEmpty && app.mockCalls(call: MockCall.exportBackup) == 0)

            export.password.value = "wrong"
            await export.export(to: paths)
            #expect(paths.asked.map(\.name) == [exportName(file: .backup)] && paths.asked.map(\.ext) == ["rokanbackup"])
            #expect(export.problem?.isEmpty == false && export.exported == nil && export.password.value.isEmpty)
            #expect(!FileManager.default.fileExists(atPath: file.path))

            paths.answer = nil
            export.password.value = password
            let calls = app.mockCalls(call: MockCall.exportBackup)
            await export.export(to: paths)
            #expect(app.mockCalls(call: MockCall.exportBackup) == calls)
            #expect(export.password.value == password && export.problem == nil && !export.pending)
        } else {
            app.mockFailNext(call: MockCall.exportBackup)
            await export.export(to: paths)
            #expect(export.problem?.isEmpty == false && export.exported == nil)
        }
        paths.answer = file.path
        await export.export(to: paths)
        #expect(export.exported == file.path && export.problem == nil && export.password.value.isEmpty)
        #expect(try Data(contentsOf: file).prefix(8) == Data("ROKANBAK".utf8))
        security.cancel()
        #expect(security.sheet == nil && export.exported == nil)
    }

    @Test(arguments: [false, true]) func restorePickerAndSecretLifetime(otherRoot: Bool) async throws {
        let fixture = otherRoot ? try await Fixture.make(Fixture.populated) : try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let flow = fixture.model.restore
        let backup = try backup(otherRoot: otherRoot)
        let picker = PickerDouble(backup.path)
        flow.start(picker: picker)
        try await fixture.waitUntil { flow.snapshot.step == (otherRoot ? .words : .password) }
        #expect(picker.asked.map(\.types) == [[try #require(UTType(filenameExtension: "rokanbackup"))]])
        let buffer = otherRoot ? flow.words : flow.password
        buffer.value = "wrong"
        flow.submit()
        try await fixture.waitUntil { flow.snapshot.problem != nil }
        #expect(buffer.value == (otherRoot ? "wrong" : ""))
        buffer.value = otherRoot ? backup.words : password
        flow.submit()
        try await fixture.waitUntil { !flow.snapshot.busy }
        #expect(buffer.value.isEmpty)
    }

    @Test func restoreRejectsStalePickerAndWordFileReads() async throws {
        let fixture = try await Fixture.unlocked(password: password)
        defer { fixture.model.shutdown() }
        let (model, flow) = (fixture.model, fixture.model.restore)
        let backup = try backup(otherRoot: true)
        let picker = PickerDouble(backup.path)
        let reader = ReaderDouble()
        picker.hold()
        flow.start(picker: picker)
        try await fixture.waitUntil { picker.waiting }
        flow.close()
        picker.release()
        for step in ["closed", "replaced", "locked", "current"] {
            flow.start(picker: picker)
            try await fixture.waitUntil { flow.snapshot.step == .words }
            let task = RecoveryWordsField.readFile(into: flow.words, picker: picker, model: model, flow: flow, read: reader.read)
            try await fixture.waitUntil { reader.reading }
            switch step {
            case "closed": flow.close()
            case "replaced":
                flow.start(picker: picker)
                try await fixture.waitUntil { flow.snapshot.step == .words }
            case "locked":
                flow.password.value = "typed"
                flow.words.value = "typed"
                await model.lockApp()
                try await fixture.waitUntil { flow.snapshot.step == nil }
                #expect(flow.password.value.isEmpty && flow.words.value.isEmpty)
                await model.unlock(password: password)
                try await fixture.waitUntil { !model.lock.locked }
            default: break
            }
            reader.complete(backup.words)
            await task.value
            #expect(flow.words.value == (step == "current" ? backup.words : ""))
            flow.close()
        }
    }

    @Test func replacedInspectionCannotStageAndCancellingReturnsToShell() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let flow = fixture.model.restore
        let path = try backup(otherRoot: false).path
        for replace in [true, false] {
            flow.start(picker: PickerDouble(path))
            try await fixture.waitUntil { if case .confirm = flow.snapshot.step { true } else { false } }
            if replace { _ = try await fixture.app.inspectBackup(path: path, password: nil, words: nil) }
            flow.confirm()
            try await fixture.waitUntil { !flow.snapshot.busy }
            if replace {
                #expect(flow.snapshot.step == .failed && flow.snapshot.problem == L("error-restore-stale"))
                #expect(fixture.app.mockCalls(call: MockCall.stageRestore) == 0)
                flow.close()
            }
        }
        try await fixture.waitUntil { fixture.model.screen == .restorePending }
        flow.cancelPending()
        try await fixture.waitUntil { fixture.model.screen == .shell }
    }

    @Test func theMissingKeyPageTakesTheWords() async throws {
        let fixture = try await Fixture.make(.rootMissing)
        defer { fixture.model.shutdown() }
        let (model, flow) = (fixture.model, fixture.model.restore)
        let backup = try backup(otherRoot: false)

        flow.start(picker: PickerDouble(backup.path))
        try await fixture.waitUntil { flow.snapshot.step == .words }
        #expect(flow.snapshot.step == .words && flow.snapshot.rootMissing)
        flow.words.value = backup.words
        flow.submit()
        try await fixture.waitUntil { !flow.snapshot.busy }
        guard case .confirm(_, let sameRoot, let replacesData) = flow.snapshot.step else {
            Issue.record("step is \(String(describing: flow.snapshot.step))")
            return
        }
        #expect(
            restorePlan(sameRoot: sameRoot, replacesData: replacesData, rootMissing: flow.snapshot.rootMissing, password: model.lock.password).notes
                .contains("ui-backup-restore-no-password")
        )
        flow.confirm()
        try await fixture.waitUntil { model.screen == .restorePending && !flow.snapshot.busy }
        flow.cancelPending()
        try await fixture.waitUntil { !model.restorePending }
    }
}
