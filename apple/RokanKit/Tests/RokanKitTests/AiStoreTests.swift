import AppKit
import RokanCore
@testable import RokanKit
import Testing

@MainActor @Suite(.serialized) final class AiStoreTests {
    private let fixture: Fixture
    private let ai: AiStore

    init() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        self.fixture = fixture
        ai = stores.ai
    }

    isolated deinit { fixture.model.shutdown() }

    private func loadSecrets() async {
        ai.section = .secrets
        await ai.reload()
    }

    @Test(arguments: [false, true]) func secretsAreConcealedOnSelectionChangeOrLock(lock: Bool) async throws {
        if lock { try await fixture.app.setPassword(current: nil, newPassword: "pw") }
        await loadSecrets()
        #expect(ai.secrets.count == 3)
        let row = try #require(ai.selectedSecret)
        let name = try #require(row.vars.first)
        #expect(ai.visibleValue(name) == nil)
        #expect(fixture.app.mockCalls(call: MockCall.secretValues) == 0)
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        if lock {
            await ai.toggleSecret(name, id: row.id, detail: ai.detail)?.value
            #expect(ai.visibleValue(name) != nil)
            fixture.lockUnseen()
            #expect(ai.visibleValue(name) == nil)
            await ai.copySecret(name, id: row.id, detail: ai.detail, to: SystemPasteboard(name: board.name))?.value
            #expect(board.string(forType: .string) == nil)
            try await fixture.waitUntil { ai.secrets.isEmpty && ai.secretSelection == nil }
            return
        }
        let pending = ai.copySecret(name, id: row.id, detail: ai.detail, to: SystemPasteboard(name: board.name))
        ai.secretSelection = ai.secrets.last?.id
        ai.secretSelection = row.id
        await pending?.value
        #expect(board.string(forType: .string) == nil)
        await ai.copySecret(name, id: row.id, detail: ai.detail, to: SystemPasteboard(name: board.name))?.value
        #expect(board.string(forType: .string) == "demo")
        #expect(ai.visibleValue(name) == nil)
        await ai.toggleSecret(name, id: row.id, detail: ai.detail)?.value
        #expect(ai.visibleValue(name) == "demo")
        ai.secretSelection = ai.secrets.last?.id
        ai.secretSelection = row.id
        #expect(ai.visibleValue(name) == nil)
        await ai.toggleSecret(name, id: row.id, detail: ai.detail)?.value
        ai.section = .keys
        ai.section = .secrets
        #expect(ai.visibleValue(name) == nil)
        await ai.toggleSecret(name, id: row.id, detail: ai.detail)?.value
        ai.dismiss()
        #expect(ai.visibleValue(name) == nil)
    }

    @Test func aPickerReturningAfterUnlockCannotReplaceTheEditor() async throws {
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        await loadSecrets()
        let picker = PickerDouble("stale.env")
        picker.hold()
        let picking = Task { await ai.importSecret(using: picker) }
        try await fixture.waitUntil { picker.waiting }
        fixture.lockUnseen(unlockWith: "pw")
        fixture.model.syncLock()
        await ai.editSecret()
        let draft = try #require(ai.secretDraft)
        picker.release()
        await picking.value
        #expect(ai.secretDraft === draft && ai.sheet == .secret)
    }

    @Test(arguments: [false, true]) func importingSecretsClearsValuesOnlyOnSuccess(retry: Bool) async throws {
        await loadSecrets()
        let picker = PickerDouble(nil)
        await ai.importSecret(using: picker)
        #expect(ai.sheet == nil)
        picker.answer = "fixture.txt"
        await ai.importSecret(using: picker)
        #expect(picker.asked.last?.directory == false && picker.asked.last?.showHidden == true && ai.sheet == .secretPreview)
        ai.acceptImport()
        let draft = try #require(ai.secretDraft)
        #expect(ai.sheet == .secret && draft.fields.first?.name == "API_TOKEN" && draft.fields.first?.value.value == "demo")
        if retry {
            draft.name = try #require(ai.secrets.first?.name)
            if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
            #expect(ai.error != nil && ai.importedPath == nil && ai.sheet == .secret)
            #expect(draft.fields.first?.value.value == "demo")
            draft.name = "retry"
            if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
            fixture.app.mockFailNext(call: MockCall.trashFile)
            await ai.trashImport { _ in Issue.record("Mock import attempted a move") }
            #expect(ai.error != nil && ai.importedPath == "fixture.txt")
            await ai.trashImport { _ in }
            #expect(ai.error == nil && ai.importedPath == nil)
            return
        }
        draft.name = "production"
        draft.platform = .aws
        draft.note = "storage"
        if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
        #expect(ai.sheet == nil && ai.secretDraft == nil && ai.importedPath == picker.answer)
        #expect(draft.fields.first?.value.value == "")
        let row = try #require(ai.selectedSecret)
        #expect(row.name == "production" && row.note == "storage" && row.platform == .aws)
        #expect(row.vars == ["API_TOKEN"] && row.keyCount == 0)
        var moved: URL?
        await ai.trashImport { moved = $0 }
        #expect(moved == nil && ai.importedPath == nil)
        await ai.editSecret(row)
        let edit = try #require(ai.secretDraft)
        edit.name = "renamed"
        edit.fields[0].value.value = "changed"
        if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
        #expect(ai.selectedSecret?.id == row.id && ai.selectedSecret?.name == "renamed" && ai.visibleValue("API_TOKEN") == nil)
        await ai.toggleSecret("API_TOKEN", id: row.id, detail: ai.detail)?.value
        #expect(ai.visibleValue("API_TOKEN") == "changed")
    }

    @Test func manualSecretFieldsAreOrderedAndCleared() async throws {
        ai.section = .secrets
        await ai.editSecret()
        let draft = try #require(ai.secretDraft)
        let first = try #require(draft.fields.first)
        first.name = "TOKEN"
        first.value.value = "demo"
        draft.name = "build"
        draft.addField()
        let last = try #require(draft.fields.last)
        last.name = "API_ID"
        last.value.value = "demo"
        #expect(draft.valid && draft.fields.map(\.name) == ["TOKEN", "API_ID"])
        draft.removeField(first)
        #expect(first.value.value.isEmpty)
        ai.dismiss()
        #expect(last.value.value.isEmpty && ai.secretDraft == nil)
    }

    @Test func mockImportNeverMovesARealFile() async throws {
        let files = FileManager.default
        let dir = files.temporaryDirectory.appending(path: UUID().uuidString)
        try files.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? files.removeItem(at: dir) }
        let source = dir.appending(path: "fixture.txt")
        let target = dir.appending(path: "trash")
        try Data("A=1".utf8).write(to: source)
        await ai.importSecret(using: PickerDouble(source.path))
        ai.acceptImport()
        ai.secretDraft?.name = "local"
        if let draft = ai.secretDraft { await ai.saveSecret(draft)?.value }
        #expect(ai.importedPath == source.path)
        await ai.trashImport { try files.moveItem(at: $0, to: target) }
        #expect(try Data(contentsOf: source) == Data("A=1".utf8))
        #expect(!files.fileExists(atPath: target.path))
    }

    @Test(arguments: [false, true]) func createdKeyOnlyCopiesEnabledFormatsOnce(mcp: Bool) async throws {
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        let copy = SystemPasteboard(name: board.name)
        await ai.configureMcp(mcp, port: 48200)
        ai.edit()
        await ai.saveKey(ticket: ai.presentation, id: nil, name: "test", tier: .readOnly, scope: .connections(ids: [Fixture.Showcase.hosts[0]]), expiresAt: nil)?.value
        let result = try #require(ai.created)
        #expect((result.mcpConfig != nil) == mcp)
        ai.copyConfig(to: copy)
        #expect(board.string(forType: .string) == result.mcpConfig)
        ai.copyEnvironment(to: copy)
        #expect(board.string(forType: .string) == result.envLine)
        ai.dismiss()
        board.clearContents()
        await ai.reload()
        ai.copyConfig(to: copy)
        #expect(ai.created == nil)
        #expect(board.string(forType: .string) == nil)
        #expect(ai.keys.contains { $0.id == result.row.id && $0.prefix != result.secret })
    }

    @Test func saveRegistersBeforeYieldAndKeepsTheOriginalPermissions() async throws {
        await ai.reload()
        let first = try #require(ai.keys.first)
        let other = try #require(ai.keys.last)
        ai.edit(first)
        let count = try fixture.holdNext(MockCall.updateAccessKey)
        defer { _ = fixture.app.mockRelease(call: MockCall.updateAccessKey) }
        let scope = AccessScope.connections(ids: [Fixture.Showcase.hosts[0]])
        let save = ai.saveKey(ticket: ai.presentation, id: first.id, name: "edited", tier: .readOnly, scope: scope, expiresAt: nil)
        #expect(ai.saving)
        try await fixture.waitUntil { self.fixture.app.mockCalls(call: MockCall.updateAccessKey) > count }
        ai.dismiss()
        ai.edit(other)
        #expect(fixture.app.mockRelease(call: MockCall.updateAccessKey))
        await save?.value
        let keys = try await fixture.app.ai().keys()
        let edited = try #require(keys.first { $0.id == first.id })
        #expect(edited.tier == .readOnly && edited.scope == scope && edited.name == "edited")
        #expect(ai.editing == other && keys.contains(other))
        #expect(fixture.app.mockCalls(call: MockCall.updateAccessKey) == count + 1)
    }

    @Test func consentShowsImpactAndActions() async throws {
        await loadSecrets()
        let prompt = AnsweringConfirmer(false)
        for count: UInt32 in [2, 0] {
            let row = try #require(ai.secrets.first { $0.keyCount == count })
            await ai.deleteSecret(row, using: prompt)
            let question = try #require(prompt.asked.last)
            #expect(question.action == L("ui-ai-secret-delete") && question.cancel == L("ui-cancel"))
            if count == 0 {
                #expect(question.grants.isEmpty && question.message == L("ui-ai-secret-delete-note"))
            } else {
                #expect(question.message.contains(L("ui-ai-secret-delete-impact")))
                #expect(question.grants == [SecretGrant(name: "Claude Code", tier: .full), SecretGrant(name: "Status checks", tier: .readOnly)])
            }
        }
        await ai.revoke(try #require(ai.keys.first), using: prompt)
        let revoke = try #require(prompt.asked.last)
        #expect(revoke.message == L("ui-ai-revoke-note"))
        #expect(revoke.action == L("ui-ai-revoke") && revoke.cancel == L("ui-cancel"))
        await ai.installSkill(dir: nil, using: prompt)
        await ai.installSkill(dir: nil, using: prompt)
        #expect(prompt.asked.last?.identifier == "ai-overwrite" && prompt.asked.last?.cancel == L("ui-cancel"))
    }

    @Test(arguments: [true, false]) func historyRejectsMismatchedPages(metadata: Bool) async throws {
        await ai.reload()
        let model = fixture.app.ai()
        let rows = ai.calls
        var stale = model.state()
        model.setFilter(filter: CallFilter(keyId: nil, connectionId: nil, result: .denied))
        if metadata {
            stale.historyVersion = model.state().historyVersion
            stale.recordsVersion += 1
        }
        #expect(!ai.loadCalls(stale, previous: nil))
        #expect(ai.calls == rows && ai.history == rows)
        try await fixture.waitUntil { self.ai.filter.result == .denied }
        #expect(!ai.calls.isEmpty && ai.calls.allSatisfy { $0.result == .denied })
    }

    @Test func clearingHistoryReleasesArguments() async throws {
        await ai.reload()
        await ai.showArguments(try #require(ai.calls.first))
        #expect(ai.arguments != nil)
        await ai.clear(using: AnsweringConfirmer(true))
        #expect(ai.calls.isEmpty && ai.arguments == nil)
    }

    @Test func displaySurvivesAnotherRowsArguments() async throws {
        await ai.reload()
        let row = try #require(ai.history.first { $0.tool == "exec" })
        let other = try #require(ai.history.first { $0.id != row.id })
        let count = try fixture.holdNext(MockCall.callArgs)
        defer { _ = fixture.app.mockRelease(call: MockCall.callArgs) }
        let display = Task { await ai.display(row) }
        try await fixture.waitUntil { self.fixture.app.mockCalls(call: MockCall.callArgs) > count }
        await ai.showArguments(other)
        #expect(ai.arguments != nil)
        ai.dismiss()
        #expect(fixture.app.mockRelease(call: MockCall.callArgs))
        #expect(await display.value?.arguments == "uptime")
    }

    @Test func aShownKeyExpiresWithoutAnotherEvent() async throws {
        ai.edit()
        let soon = Int64(Date.now.timeIntervalSince1970) + 2
        await ai.saveKey(ticket: ai.presentation, id: nil, name: "test", tier: .readOnly, scope: .connections(ids: [Fixture.Showcase.hosts[0]]), expiresAt: soon)?.value
        let id = try #require(ai.created?.row.id)
        try await fixture.waitUntil { ai.validity[id]?.active == true }
        ai.setVisible(true)
        try await Fixture.waitUntil(seconds: 10) { ai.validity[id]?.expired == true }
        #expect(ai.validity[id]?.active == false)
    }

    @Test func lockingPreventsCopyBeforeBridgeDelivery() async throws {
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        ai.edit()
        await ai.saveKey(ticket: ai.presentation, id: nil, name: "test", tier: .readOnly, scope: .connections(ids: [Fixture.Showcase.hosts[0]]), expiresAt: nil)?.value
        try #require(ai.created != nil)
        let row = try #require(ai.history.first { $0.tool == "exec" })
        #expect(await ai.display(row)?.arguments == "uptime")
        let board = NSPasteboard(name: .init(UUID().uuidString))
        defer { board.releaseGlobally() }
        fixture.lockUnseen()
        ai.copyEnvironment(to: SystemPasteboard(name: board.name))
        #expect(board.string(forType: .string) == nil)
        #expect(await ai.display(row) == nil)
        try await fixture.waitUntil { ai.created == nil && ai.keys.isEmpty && ai.history.isEmpty }
    }
}
