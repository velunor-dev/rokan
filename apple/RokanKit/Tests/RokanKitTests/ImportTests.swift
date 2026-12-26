// Import sheet tests cover preview, selection, credentials and commit through the model and hosted rows.
// Simulate dropdown changes only when the choice differs so a mixed selection cannot mask a missed update.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

final class RecordingImport: ImportProtocol, @unchecked Sendable {
    private let real: any ImportProtocol
    private let lock = NSLock()
    private var recorded: [String] = []
    private var destinations: [ImportTarget] = []
    var targets: [ImportTarget] { lock.withLock { destinations } }
    private var inputs: [(kind: SourceKind, path: String?)] = []
    private var failedRead: String?

    init(_ real: any ImportProtocol) {
        self.real = real
    }

    var calls: [String] { lock.withLock { recorded } }
    var reads: [(kind: SourceKind, path: String?)] { lock.withLock { inputs } }

    func failReads(_ message: String) { lock.withLock { failedRead = message } }

    private func record(_ call: String) { lock.withLock { recorded.append(call) } }

    func begin() async throws { try await real.begin() }

    func beginRead(kind: SourceKind, path: String?) throws -> ImportRequest? {
        let failed = lock.withLock {
            recorded.append("read")
            inputs.append((kind, path))
            return failedRead != nil
        }
        if failed { throw AppError.Failed(message: "read") }
        return try real.beginRead(kind: kind, path: path)
    }

    func setSelected(index: UInt32, on: Bool) throws { try real.setSelected(index: index, on: on) }
    func selectAll(on: Bool) { real.selectAll(on: on) }
    func overwriteDuplicates(on: Bool) { real.overwriteDuplicates(on: on) }
    func setKeyImport(index: UInt32, import: Bool) throws { try real.setKeyImport(index: index, import: `import`) }

    func setPassphrase(index: UInt32, passphrase: String?) throws {
        record("setPassphrase")
        try real.setPassphrase(index: index, passphrase: passphrase)
    }

    func approval(target: ImportTarget) async throws -> ImportApproval? { try await real.approval(target: target) }
    func beginCommit(target: ImportTarget, approval: MoveApproval?) throws -> ImportRequest {
        lock.withLock {
            destinations.append(target)
            recorded.append("commit")
        }
        return try real.beginCommit(target: target, approval: approval)
    }
    func finishCommit(ticket: ImportRequest) async throws { try await real.finishCommit(ticket: ticket) }
    func busy() -> Bool { real.busy() }
    func settled() async { await real.settled() }

    func dismiss(form: UInt64) { record("close"); real.dismiss(form: form) }
    func close(form: UInt64) -> Bool {
        record("close")
        return real.close(form: form)
    }

    func state() -> ImportSnapshot {
        var snapshot = real.state()
        if let failedRead = lock.withLock({ failedRead }) {
            snapshot.step = .choose
            snapshot.error = failedRead
        }
        return snapshot
    }
}

@MainActor struct ImportTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let store: ImportStore
        let recording: RecordingImport
        let window: WindowState
        let picker: PickerDouble

        func open() async -> ImportModel {
            window.sheet = .importer
            let m = ImportModel(importer: store, window: window, picker: picker)
            await m.begin()
            return m
        }

        func preview() async throws -> ImportModel {
            let m = await open()
            try #require(store.snapshot.step == .preview)
            return m
        }
    }

    private static func tempPath(_ name: String) -> String {
        FileManager.default.temporaryDirectory.appendingPathComponent("rokan-import-\(UUID().uuidString)/\(name)").path
    }

    private static func scene() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let recording = RecordingImport(fixture.app.import())
        return Scene(
            fixture: fixture, stores: stores, store: ImportStore(importer: recording, bridge: fixture.bridge), recording: recording,
            window: WindowState(), picker: PickerDouble(Self.tempPath("hosts.csv"))
        )
    }

    private func row(_ m: ImportModel, _ index: UInt32) throws -> ImportRow {
        try #require(m.importer.snapshot.rows.first { $0.index == index })
    }

    @Test func sourcesAndRead() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        #expect(m.sourceChoices.map(\.identifier) == ["import-source-ssh", "import-source-finalshell", "import-source-csv", "import-source-json"])
        #expect(m.sourceChoices.map(\.title) == [L("ui-import-source-ssh"), "FinalShell", L("ui-import-source-csv"), "JSON"])
        #expect(s.store.snapshot.step == .preview)
        #expect(s.store.snapshot.rows.map { ImportModel.identifier($0) } == (0..<6).map { "import-row-\($0)" })
        #expect(s.store.snapshot.skipped.count == 1)
    }

    @Test func reportCountsUseLabelCount() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await Self.scene()
            defer { s.fixture.model.shutdown() }
            try await s.fixture.speaking("zh-Hans") {
                let report = ReportView(created: 2, overwritten: 1, keys: 3, passwordFailed: [], warnings: [])
                #expect(ImportReport.counts(report).map(\.name) == ["created", "overwritten", "keys"])
                #expect(
                    ImportReport.counts(report).map(\.text) == [
                        labelCount(id: "ui-import-create-n", n: 2), labelCount(id: "ui-import-overwrite-n", n: 1),
                        labelCount(id: "ui-import-keys-n", n: 3),
                    ]
                )
            }
        }
    }

    @Test func aFoldedSectionStaysFoldedAfterARead() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        await m.choose()
        let section = try #require(s.store.snapshot.sections.first)
        #expect(m.heading(ImportSection(group: "", rows: [3], skipped: [0])) == L("ui-import-section", ["group": L("ui-group-none"), "n": "2"]))
        m.toggleSection(section)
        await m.choose()
        #expect(m.isFolded(try #require(s.store.snapshot.sections.first)))
        m.toggleSection(section)
        #expect(!m.isFolded(section))
    }

    @Test func nothingIsChosenUntilTheSourcesAreKnown() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        s.window.importSource = .csv
        let entered = try s.fixture.holdNext(MockCall.importSources)
        defer { _ = s.fixture.app.mockRelease(call: MockCall.importSources) }
        let m = ImportModel(importer: s.store, window: s.window, picker: s.picker)
        let opening = Task { await m.begin() }
        try await s.fixture.waitUntil { s.fixture.app.mockCalls(call: MockCall.importSources) > entered }
        await m.read(.json)
        await m.choose()
        #expect(s.recording.reads.isEmpty && s.picker.asked.isEmpty)
        #expect(s.fixture.app.mockRelease(call: MockCall.importSources))
        await opening.value
        #expect(m.kind == .csv && s.recording.reads.map(\.kind) == [.csv])
        await m.read(.sshConfig)
        #expect(m.showsPreview && s.store.snapshot.path != nil)
    }

    @Test func onlyTheFilesOfAConfigAreShortened() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        let group = NSHomeDirectory() + "/work"
        for (kind, shown) in [(SourceKind.sshConfig, "~/work"), (.json, group)] {
            await m.read(kind)
            #expect(m.heading(ImportSection(group: group, rows: [0], skipped: [])) == L("ui-import-section", ["group": shown, "n": "1"]))
        }
    }

    @Test func aNewReadAndANewFormDropTheErrorOfTheStore() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        s.store.setSelected(index: 99, on: true)
        #expect(m.error != nil)
        await m.read(.csv)
        #expect(m.error == nil)
        s.store.setSelected(index: 99, on: true)
        #expect(m.error != nil)
        await s.store.begin()
        #expect(m.error == nil)
    }

    @Test func theShownSourceReadsItselfOnce() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        s.window.importSource = .csv
        let m = ImportModel(importer: s.store, window: s.window, picker: s.picker)
        #expect(m.kind == .csv)
        s.window.importSource = nil
        await m.begin()
        #expect(m.kind == .sshConfig && m.canCommit && m.showsPreview)
        let index = try #require(s.store.snapshot.keys.first?.index)
        m.passphrase(index).value = "1"
        await m.read(.sshConfig)
        #expect(s.recording.reads.count == 1 && m.passphrase(index).value == "1")
        await m.read(.csv)
        #expect(m.kind == .csv && !m.canCommit && !m.showsPreview && m.passphrase(index).value.isEmpty)
        await m.read(.sshConfig)
        #expect(s.recording.reads.count == 3 && m.canCommit && m.showsPreview)
    }

    @Test(arguments: [SourceKind.sshConfig, .finalShell, .csv, .json])
    func staleCommitRefreshesTheChosenSource(kind: SourceKind) async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        await m.read(kind)
        await m.choose()
        let input = try #require(s.recording.reads.last)
        #expect(input.kind == kind)
        #expect(input.path == s.picker.answer)
        #expect(m.duplicateChoices.map(\.value).contains(try #require(m.duplicates)))
        s.store.overwriteDuplicates(on: true)
        #expect(try row(m, 2).action == .overwrite && m.duplicates == "overwrite")
        let reads = s.recording.reads.count
        let index = try #require(s.store.snapshot.keys.first?.index)
        m.passphrase(index).value = "1"
        try await s.fixture.app.hosts().setFavorite(ids: [Fixture.Showcase.hosts[9]], favorite: true)
        await m.commit(using: AnsweringConfirmer(true))
        #expect(s.recording.reads.count == reads)
        #expect(m.kind == kind && m.showsPreview)
        #expect(s.store.snapshot.notice != nil)
        #expect(try row(m, 2).action == .skip)
        #expect(s.store.snapshot.keys.first?.passphraseSet == true)
    }

    @Test func targetGroupChoices() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        let groups = s.store.snapshot.groups
        #expect(!groups.isEmpty)
        #expect(m.targetChoices.map(\.identifier) == ["import-target-keep"] + groups.map { "import-target-\($0.id)" } + ["import-target-new"])
        #expect(m.targetChoices.map(\.title) == [L("ui-import-target-keep")] + groups.map(\.title) + [L("ui-import-target-new")])
        #expect(m.targetSelection == "keep" && m.target == .keep)
        m.chooseTarget("new")
        #expect(!m.canCommit)
        m.newGroupName = "Imported"
        #expect(m.canCommit && m.target == .new(name: "Imported"))
        m.chooseTarget(groups[0].id)
        #expect(m.canCommit && m.target == .existing(id: groups[0].id))
    }

    @Test func pickerKinds() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        await m.read(.finalShell)
        s.picker.answer = Self.tempPath("finalshell")
        await m.choose()
        #expect(s.picker.asked.last?.directory == true)
        #expect(s.store.snapshot.path == s.picker.answer)
        #expect(s.store.snapshot.step == .preview)
        #expect(s.store.snapshot.skipped.filter { $0.reason.hasPrefix("In the trash") }.map(\.name) == ["deleted-itself", "in-trashed-folder"])

        s.picker.answer = nil
        for kind in [SourceKind.csv, .json] {
            await m.read(kind)
            let reads = s.recording.reads.count
            await m.choose()
            #expect(s.picker.asked.last?.directory == false)
            #expect(s.picker.asked.last?.types == (kind == .csv ? [.commaSeparatedText] : [.json]))
            #expect(s.recording.reads.count == reads && s.store.snapshot.path == nil)
        }
    }

    @Test func dismissedPickerCannotReplaceTheNextPreview() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let model = await s.open()
        await model.read(.csv)
        s.picker.answer = Self.tempPath("old.csv")
        s.picker.hold()
        let picking = Task { await model.choose() }
        try await s.fixture.waitUntil { s.picker.waiting }
        model.dismissed()
        let next = try await s.preview()
        s.picker.release()
        await picking.value
        #expect(s.recording.reads.map(\.kind) == [.sshConfig, .csv, .sshConfig])
        #expect(next.canCommit)
    }

    @Test func theGridSharesTheWidthItIsGiven() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        for width: CGFloat in [600, 920, 1380] {
            let grid = ImportGrid(theme, width: width)
            #expect(abs(grid.cells[1] / width - 0.17) < 0.001)
            let fixed = grid.inset * 2 + grid.check + grid.gap * CGFloat(grid.cells.count + 1) + grid.cells.reduce(0, +)
            #expect(fixed < width)
        }
    }

    @Test func rowsKeepOneLine() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        var short = try row(m, 2)
        short.details = ["reason"]
        var long = short
        long.details = [Array(repeating: "reason", count: 60).joined(separator: " ")]
        let height = CGFloat(s.fixture.model.settings.theme.metrics.h32)
        let heights = [short, long].map { row in
            let view = NSHostingView(rootView: RowLine(model: m, row: row, grid: ImportGrid(s.fixture.model.settings.theme, width: 900)).frame(width: 900).environment(s.fixture.model.settings))
            view.frame = NSRect(x: 0, y: 0, width: 900, height: 400)
            view.layoutSubtreeIfNeeded()
            return view.fittingSize.height
        }
        #expect(heights == [height, height])
    }

    @Test func aRowOpensItsFullDescriptionBelowIt() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        let row = try row(m, 2)
        let settings = s.fixture.model.settings
        let height = { () -> CGFloat in
            let view = NSHostingView(rootView: RowLine(model: m, row: row, grid: ImportGrid(settings.theme, width: 900)).frame(width: 900).environment(settings))
            view.frame = NSRect(x: 0, y: 0, width: 900, height: 400)
            view.layoutSubtreeIfNeeded()
            return view.fittingSize.height
        }
        let closed = height()
        #expect(!m.isOpen(row))
        m.toggleDetails(row)
        #expect(m.isOpen(row))
        #expect(height() > closed + CGFloat(row.details.count - 1) * CGFloat(settings.theme.metrics.body))
        m.toggleDetails(row)
        #expect(!m.isOpen(row))
        #expect(height() == closed)
    }

    @Test func onlyARowWithDetailsOffersToShowThem() async throws {
        let s = try await Self.scene()
        AX.enable(true)
        defer {
            AX.enable(false)
            s.fixture.model.shutdown()
        }
        let m = try await s.preview()
        var plain = try row(m, 2)
        plain.details = []
        var detailed = plain
        detailed.index += 100
        detailed.details = ["reason"]
        let settings = s.fixture.model.settings
        let grid = ImportGrid(settings.theme, width: 900)
        let rows = VStack(spacing: 0) {
            RowLine(model: m, row: plain, grid: grid)
            RowLine(model: m, row: detailed, grid: grid)
        }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = NSHostingView(rootView: rows.frame(width: 900).environment(settings))
        try await s.fixture.waitUntil { AX.find(ImportModel.identifier(detailed), in: window) != nil }
        let show = L("ui-import-show-details")
        #expect(!AX.perform(show, on: try #require(AX.find(ImportModel.identifier(plain), in: window))))
        #expect(!m.isOpen(plain))
        #expect(AX.perform(show, on: try #require(AX.find(ImportModel.identifier(detailed), in: window))))
        #expect(m.isOpen(detailed))
    }

    @Test func passphraseFlow() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        var key = try #require(m.importer.snapshot.keys.first)
        #expect(ImportModel.keyCheckable(key))
        m.setKeyImport(key, on: false)
        key = try #require(m.importer.snapshot.keys.first)
        #expect(!ImportModel.showsPassphrase(key))
        m.setKeyImport(key, on: true)
        key = try #require(m.importer.snapshot.keys.first)
        #expect(ImportModel.showsPassphrase(key))
        m.passphrase(key.index).value = "1"
        m.commitPassphrase(key.index)
        #expect(m.importer.snapshot.keys.first?.passphraseSet == true)
        #expect(m.passphrase(key.index).value.isEmpty)

        let s2 = try await Self.scene()
        defer { s2.fixture.model.shutdown() }
        let m2 = try await s2.preview()
        let index = try #require(m2.importer.snapshot.keys.first?.index)
        m2.passphrase(index).value = "1"
        let before = s2.recording.calls.count
        await m2.commit(using: AnsweringConfirmer(true))
        #expect(Array(s2.recording.calls.dropFirst(before)) == ["setPassphrase", "commit"])
        #expect(m2.passphrase(index).value.isEmpty)
        #expect(s2.store.snapshot.report?.keys == 1)
    }

    @Test func closeDropsBatchAndPassphrases() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        let index = try #require(m.importer.snapshot.keys.first?.index)
        m.passphrase(index).value = "1"
        m.commitPassphrase(index)
        #expect(m.importer.snapshot.keys.first?.passphraseSet == true)
        m.close()
        #expect(s.recording.calls.last == "close")
        #expect(m.passphrase(index).value.isEmpty)
        #expect(s.window.sheet == nil)
        #expect(s.store.snapshot.rows.isEmpty && s.store.snapshot.keys.isEmpty)
        let m2 = try await s.preview()
        m2.passphrase(index).value = "1"
        let before = s.recording.calls.count
        m2.close()
        #expect(!s.recording.calls.dropFirst(before).contains("setPassphrase"))
        #expect(s.recording.calls.last == "close")
        #expect(m2.passphrase(index).value.isEmpty)

        let m3 = try await s.preview()
        m3.passphrase(index).value = "1"
        m3.dismissed()
        #expect(s.recording.calls.last == "close")
        #expect(m3.passphrase(index).value.isEmpty)
        #expect(s.store.snapshot.step == .choose)
    }

    @Test func declinedGroupCanBeApprovedAndDismissedDuringCommit() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        m.chooseTarget(Fixture.Showcase.databases)
        let prompt = AnsweringConfirmer(false)
        await m.commit(using: prompt)
        #expect(s.recording.targets.isEmpty && m.canCommit && s.store.snapshot.step == .preview)
        prompt.answer = true
        let count = try s.fixture.holdNext(MockCall.commitImport)
        defer { _ = s.fixture.app.mockRelease(call: MockCall.commitImport) }
        let commit = Task { await m.commit(using: prompt) }
        try await s.fixture.waitUntil { s.fixture.app.mockCalls(call: MockCall.commitImport) > count }
        #expect(s.recording.targets == [.existing(id: Fixture.Showcase.databases)])
        m.dismissed()
        #expect(s.store.snapshot.step == .committing)
        #expect(s.fixture.app.mockRelease(call: MockCall.commitImport))
        await commit.value
        #expect(s.store.snapshot.step == .choose && s.store.snapshot.report == nil)
        _ = try await s.preview()
        m.dismissed()
        #expect(s.store.snapshot.step == .preview)
    }

    @Test func aKeyThatComesDuringTheQuestionIsAskedAbout() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        m.chooseTarget(Fixture.Showcase.databases)
        let prompt = AnsweringConfirmer(true)
        prompt.hold()
        let commit = Task { await m.commit(using: prompt) }
        try await s.fixture.waitUntil { prompt.waiting }
        _ = try await s.fixture.app.ai().createKey(
            name: "Newcomer", tier: .readOnly, desktop: .none, scope: .groups(ids: [Fixture.Showcase.databases]), expiresAt: nil, secretIds: []
        )
        prompt.release()
        await commit.value
        #expect(prompt.asked.map { $0.message.contains("Newcomer") } == [false, true])
        #expect(s.fixture.app.mockCalls(call: MockCall.commitImport) == 1 && s.store.snapshot.step == .done)
    }

    @Test func commitShowsReport() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        s.store.setSelected(index: 2, on: true)
        let key = try #require(m.importer.snapshot.keys.first)
        #expect(key.import)
        m.passphrase(key.index).value = "1"
        let entered = try s.fixture.holdNext(MockCall.connections)
        defer { _ = s.fixture.app.mockRelease(call: MockCall.connections) }
        let commit = Task { await m.commit(using: AnsweringConfirmer(true)) }
        try await s.fixture.waitUntil {
            s.fixture.app.mockCalls(call: MockCall.connections) > entered && s.store.snapshot.step == .done
        }
        #expect(m.busy)
        m.close()
        #expect(s.window.sheet == .importer)
        #expect(s.fixture.app.mockRelease(call: MockCall.connections))
        await commit.value
        #expect(s.store.snapshot.step == .done)
        let report = try #require(s.store.snapshot.report)
        #expect((report.created, report.overwritten, report.keys) == (4, 1, 1))
        #expect(report.passwordFailed.count == 1)
        #expect(report.warnings.count == 1)
        try await s.fixture.waitUntil { s.stores.hosts.snapshot.total == Fixture.Showcase.total + 4 }
        m.close()
        #expect(s.recording.calls.last == "close")
        #expect(s.window.sheet == nil)
        #expect(s.store.snapshot.report == nil)
    }

    @Test func readErrorShown() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = await s.open()
        s.recording.failReads("bad csv")
        await m.choose()
        #expect(s.recording.calls.last == "read")
        #expect(m.error == "bad csv")
        #expect(s.store.snapshot.step == .choose)
    }

    @Test func noticeShown() async throws {
        let s = try await Self.scene()
        defer { s.fixture.model.shutdown() }
        let m = try await s.preview()
        #expect(m.notice == nil)
        s.store.setSelected(index: 2, on: true)
        await s.stores.hosts.setTags(id: Fixture.Showcase.hosts[9], tags: ["changed"])
        await m.commit(using: AnsweringConfirmer(true))
        let notice = try #require(s.store.snapshot.notice)
        #expect(m.notice == notice)
        #expect(m.canCommit)
        await m.commit(using: AnsweringConfirmer(true))
        #expect(s.store.snapshot.step == .done)
    }
}
