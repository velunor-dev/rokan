// Tests the built-in editor's windows on the showcase's files. They are real windows and their keys are sent as events.
// The mock has no way to change a file behind the app's back, so another one is renamed over it.
// The mock's log has 64 bytes to a line and a number in each. Its host runs no commands, so numbers are only known from the top.
// Other suites take turns on the main thread, so a time with an await in it has to leave room for them.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct DocumentTests {
    private static let conf = "/etc/nginx/conf.d"
    private static let logs = "/var/log/nginx"

    @MainActor private final class Scene {
        let fixture: Fixture
        let stores: Stores
        let documents: DocumentWindows
        let editor = RecordingEditor()
        let state = WindowState()
        let session: String
        let unlocks = Box(0)

        init(password: Bool = false) async throws {
            let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
            (self.fixture, self.stores) = (fixture, stores)
            if password { try await fixture.app.setPassword(current: nil, newPassword: "pw") }
            documents = DocumentWindows(
                app: fixture.model, documents: stores.documents, savesFrame: false, order: { $0.orderFrontRegardless() },
                unlock: { [unlocks] in unlocks.value += 1 }
            )
            session = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0]).session
            AX.enable(true)
        }

        isolated deinit {
            for window in documents.windows { window.close() }
            AX.enable(false)
            fixture.model.shutdown()
        }

        var files: FilesStore { stores.files }

        var actions: FileActions {
            FileActions(
                store: files, model: state.files, status: state.filesStatus, confirmer: AnsweringConfirmer(true), transfers: stores.transfers,
                picker: PickerDouble(nil), downloads: "/tmp/rokan-downloads", settings: fixture.model.settings, editor: editor,
                documents: stores.documents, presenter: documents, app: fixture.model, pasteboard: RecordingPasteboard()
            )
        }

        func enter(_ dir: String) async throws -> FilesPlace {
            #expect(await files.go(session: session, path: dir).message == nil)
            try await until { files.snapshot.path == dir && files.snapshot.status == .ready }
            return try #require(files.place)
        }

        func open(_ dir: String, _ name: String) async throws -> DocumentWindow {
            let place = try await enter(dir)
            await actions.perform(.open, at: place, revision: files.snapshot.revision, rows: [(name, name)])
            #expect(state.filesStatus.error == nil)
            return try #require(documents.windows.last)
        }

        func loaded(_ dir: String, _ name: String) async throws -> DocumentWindow {
            let window = try await open(dir, name)
            try await until { window.model.loaded }
            return window
        }

        func until(seconds: Int = 10, at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool) async throws {
            try await fixture.waitUntil(seconds: seconds, at: at) {
                documents.windows.forEach { $0.contentView?.layoutSubtreeIfNeeded() }
                return condition()
            }
        }

        func press(_ id: String, in window: NSWindow) async throws {
            try await until { AX.find(id, in: window) != nil }
            AX.press(try #require(AX.find(id, in: window)))
        }

        func key(_ code: UInt16, _ modifiers: NSEvent.ModifierFlags = .command, in window: NSWindow) throws -> Bool {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: code
            ))
            return window.performKeyEquivalent(with: event)
        }

        func replaceOnHost(_ name: String, with other: String, in dir: String = conf) async throws {
            let place = try await enter(dir)
            #expect(await files.delete(at: place, revision: files.snapshot.revision, rows: [name]).message == nil)
            try await until { files.snapshot.status == .ready && files.files.locate(session: session, rows: [name]).indexes.first.flatMap { $0 } == nil }
            #expect(await files.rename(at: try #require(files.place), revision: files.snapshot.revision, row: other, name: name).message == nil)
        }
    }

    private enum Key {
        static let s: UInt16 = 1, f: UInt16 = 3, g: UInt16 = 5, w: UInt16 = 13, l: UInt16 = 37
    }

    private func type(_ text: String, in window: DocumentWindow, at offset: Int = 0) {
        window.model.view.insertText(text, replacementRange: NSRange(location: offset, length: 0))
    }

    @Test func aFileOpensInTheChosenEditor() async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        let view = window.model.view
        #expect(s.editor.opened.isEmpty && view.string.hasPrefix("server {") && view.isEditable)
        #expect(window.model.state.name == "example.conf" && window.title == "example.conf")
        try await s.until { AX.find("document-text", in: window) != nil && AX.find("document-position", in: window) != nil }
        #expect(AX.name(try #require(AX.find("document-text", in: window))) == "example.conf")
        #expect(AX.value(try #require(AX.find("document-position", in: window))) == L("document-cursor", ["line": "1", "column": "1"]))
        try await s.until { view.layoutManager?.temporaryAttribute(.foregroundColor, atCharacterIndex: 0, effectiveRange: nil) != nil }

        let place = try #require(s.files.place)
        await s.actions.perform(.open, at: place, revision: s.files.snapshot.revision, rows: [("example.conf", "example.conf")])
        #expect(s.documents.windows.count == 1 && s.documents.windows[0] === window)

        try await s.fixture.model.settings.setFileOpener(.external)
        let index = s.fixture.app.mockTransfers()
        let opening = Task {
            await s.actions.perform(.open, at: place, revision: s.files.snapshot.revision, rows: [("legacy.conf", "legacy.conf")])
        }
        try await s.until { s.fixture.app.mockTransfers() == index + 1 && s.stores.transfers.allRows.contains { $0.name == "legacy.conf" } }
        let row = try #require(s.stores.transfers.allRows.first { $0.name == "legacy.conf" })
        #expect(s.fixture.app.mockLocal(path: s.stores.transfers.localPath(row.id), size: 12))
        #expect(s.fixture.app.mockTransferStep(index: index, step: .done))
        await opening.value
        #expect(s.editor.opened.count == 1 && s.documents.windows.count == 1)

        await s.actions.perform(.openBuiltIn, at: place, revision: s.files.snapshot.revision, rows: [("legacy.conf", "legacy.conf")])
        try await s.until { s.documents.windows.last?.model.loaded == true }
        let legacy = try #require(s.documents.windows.last)
        #expect(s.documents.windows.count == 2 && legacy.model.view.string == view.string && legacy.model.state.encoding != "UTF-8")
        #expect(legacy.frame.origin != window.frame.origin)
    }

    @Test func piecesJoinAndABinaryFileIsNotShown() async throws {
        let s = try await Scene()
        let log = try await s.loaded("/home/mock/logs", "app.log")
        #expect(log.model.view.string.utf8.count == 1_048_576 && log.model.state.pieces > 1)
        #expect(log.model.view.undoManager?.canUndo == false && !log.model.document.state().dirty)
        let binary = try await s.open("/usr/local/bin", "app")
        try await s.until { AX.find("document-open-external", in: binary) != nil }
        #expect(AX.find("document-text", in: binary) == nil && AX.find("document-save", in: binary) == nil)
        #expect(AX.texts(in: binary).contains(binary.model.state.sizeText))
        let before = s.stores.transfers.allRows.count
        try await s.press("document-download", in: binary)
        try await s.until { s.stores.transfers.allRows.count == before + 1 }
        #expect(AX.find("document-problem", in: binary) == nil)
        binary.close()
        for button in ["document-download", "document-open-external"] {
            let binary = try await s.open("/usr/local/bin", "app")
            _ = try await s.enter(Self.conf)
            try await s.press(button, in: binary)
            try await s.until { AX.find("document-problem", in: binary) != nil }
            #expect(s.actions.status.error == nil)
            binary.close()
        }
        #expect(s.stores.transfers.allRows.count == before + 1 && s.editor.opened.isEmpty)
    }

    @Test func aFailedLoadLeavesNothingToEdit() async throws {
        let s = try await Scene()
        s.fixture.app.mockFailNext(call: "files_read")
        let window = try await s.open(Self.conf, "example.conf")
        try await s.press("document-retry", in: window)
        try await s.until { window.model.loaded }
        #expect(window.model.view.string.hasPrefix("server {"))
        window.model.view.setSelectedRange(NSRange(location: 40, length: 3))
        s.fixture.app.mockFailNext(call: "files_read")
        await window.model.reload(asking: AnsweringConfirmer(false))
        try await s.until { AX.find("document-failed", in: window) != nil }
        #expect(window.model.view.string.isEmpty && !window.model.view.isEditable)
        await window.model.reload(asking: AnsweringConfirmer(false))
        try await s.until { window.model.loaded }
        window.model.view.setSelectedRange(NSRange(location: 40, length: 3))
        await window.model.reload(encoding: "windows-1252", asking: AnsweringConfirmer(false))
        try await s.until { window.model.loaded && window.model.state.encoding == "windows-1252" }
        #expect(window.model.view.selectedRange() == NSRange(location: 40, length: 3))
    }

    @Test func aSaveWritesOnlyItsWindowAndOneMoreRunsAfterIt() async throws {
        let s = try await Scene()
        let (first, second) = (try await s.loaded(Self.conf, "example.conf"), try await s.loaded(Self.conf, "legacy.conf"))
        type("# a\n", in: first)
        type("# b\n", in: second)
        try await s.until { first.model.state.dirty && second.model.state.dirty }
        try await s.until { AX.find("document-unsaved", in: first) != nil }
        let app = s.fixture.app
        let calls = app.mockCalls(call: "files_replace")
        #expect(app.mockHold(call: "files_replace"))
        #expect(try s.key(Key.s, in: first))
        try await s.until { app.mockCalls(call: "files_replace") == calls + 1 }
        type("# c\n", in: first)
        for _ in 0..<3 { #expect(try s.key(Key.s, in: first)) }
        #expect(app.mockRelease(call: "files_replace"))
        try await s.until { !first.model.state.dirty && !first.model.state.saving }
        #expect(app.mockCalls(call: "files_replace") == calls + 2 && second.model.state.dirty)

        type("# d\n", in: first)
        app.mockFailNext(call: "files_replace")
        #expect(app.mockHold(call: "files_replace"))
        #expect(try s.key(Key.s, in: first))
        try await s.until { app.mockCalls(call: "files_replace") == calls + 3 }
        #expect(try s.key(Key.s, in: first))
        #expect(app.mockRelease(call: "files_replace"))
        try await s.until { first.model.state.problem != nil && !first.model.state.saving }
        #expect(first.model.state.dirty && app.mockCalls(call: "files_replace") == calls + 3)
        try await s.press("document-retry", in: first)
        try await s.until { !first.model.state.dirty }
        let text = first.model.view.string
        #expect(text.hasPrefix("# d\n# c\n# a\nserver {"))
        first.close()
        #expect(try await s.loaded(Self.conf, "example.conf").model.view.string == text)
    }

    @Test func undoStopsAtASave() async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        let view = window.model.view
        let type = { (text: String) in view.insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0)) }
        type("1")
        #expect(await window.model.save())
        type("2")
        view.undoManager?.undo()
        #expect(view.string.hasPrefix("1server"))
    }

    @Test func aSecondSaveOfTheSameTextLeavesWhatWasTypedSince() async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        type("# a\n", in: window)
        let app = s.fixture.app
        let calls = app.mockCalls(call: "files_replace")
        #expect(app.mockHold(call: "files_replace"))
        #expect(try s.key(Key.s, in: window))
        try await s.until { app.mockCalls(call: "files_replace") == calls + 1 }
        #expect(try s.key(Key.s, in: window))
        try await Task.sleep(for: .milliseconds(20))
        type("# b\n", in: window)
        #expect(app.mockRelease(call: "files_replace"))
        try await s.until { !window.model.state.saving }
        #expect(app.mockCalls(call: "files_replace") == calls + 1 && window.model.document.state().dirty)
    }

    @Test func quittingAsksAgainAboutWhatChangedMeanwhile() async throws {
        let s = try await Scene()
        let (first, second) = (try await s.loaded(Self.conf, "example.conf"), try await s.loaded(Self.conf, "legacy.conf"))
        type("# a\n", in: first)
        let confirmer = AnsweringConfirmer(true)
        confirmer.hold()
        let gate = QuitGate(tray: s.stores.tray, confirmer: confirmer)
        var done: [Bool] = []
        guard case .ask = gate.request(settle: nil, done: { done.append($0) }) else { Issue.record("Expected a question"); return }
        try await s.until { confirmer.waiting }
        type("# b\n", in: second)
        confirmer.release()
        try await s.until { !done.isEmpty }
        #expect(done == [true] && confirmer.asked.count == 2 && confirmer.asked.last?.message.contains("legacy.conf") == true)
    }

    @Test(arguments: ["document-skip", "document-overwrite", "document-reload"])
    func aConflictIsLeftToTheUser(button: String) async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        try await s.replaceOnHost("example.conf", with: "legacy.conf")
        type("# mine\n", in: window)
        #expect(await window.model.save() == false)
        try await s.press(button, in: window)
        if button == "document-reload" {
            try await s.until { window.attachedSheet != nil }
            try await s.press("document-reload-confirm", in: try #require(window.attachedSheet))
            try await s.until { window.model.loaded && window.model.state.encoding != "UTF-8" }
        }
        try await s.until { window.model.state.problem == nil && !window.model.state.saving }
        #expect(window.model.state.dirty == (button == "document-skip"))
        #expect(window.model.view.string.hasPrefix("# mine\n") == (button != "document-reload"))
    }

    @Test func aFileThatCannotBeWrittenIsReadOnly() async throws {
        let s = try await Scene()
        let place = try await s.enter(Self.conf)
        #expect(await s.files.setMode(at: place, revision: s.files.snapshot.revision, rows: ["example.conf"], mask: 0o222, bits: 0).message == nil)
        let window = try await s.loaded(Self.conf, "example.conf")
        try await s.until { AX.find("document-problem", in: window) != nil }
        #expect(AX.find("document-save", in: window) == nil && !window.model.view.isEditable)
        #expect(try s.key(Key.f, [.command, .option], in: window))
        #expect(window.model.find.isOpen && !window.model.find.replaces)
    }

    @Test(arguments: ["cancel", "other", "confirm"])
    func closingAsksAboutUnsavedChanges(answer: String) async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        type("# mine\n", in: window)
        let calls = s.fixture.app.mockCalls(call: "files_replace")
        if answer == "confirm" {
            s.fixture.app.mockFailNext(call: "files_replace")
            #expect(try s.key(Key.w, in: window))
            try await s.until { window.attachedSheet != nil }
            try await s.press("document-close-confirm", in: try #require(window.attachedSheet))
            try await s.until { window.model.state.problem != nil && window.attachedSheet == nil }
            #expect(s.documents.windows.count == 1)
        }
        try await s.until {
            _ = try? s.key(Key.w, in: window)
            return window.attachedSheet != nil
        }
        try await s.press("document-close-\(answer)", in: try #require(window.attachedSheet))
        try await s.until { answer == "cancel" ? window.attachedSheet == nil : s.documents.windows.isEmpty }
        #expect(s.fixture.app.mockCalls(call: "files_replace") == calls + (answer == "confirm" ? 2 : 0))
        #expect(window.model.document.state().dirty == (answer != "confirm"))
    }

    @Test func aClosedWindowIsReleased() async throws {
        let s = try await Scene()
        weak var model: DocumentModel?
        weak var window: DocumentWindow?
        do {
            let opened = try await s.loaded(Self.conf, "example.conf")
            opened.model.find.open(replacing: true)
            opened.model.find.query = "server"
            try await s.until { opened.model.find.total != nil }
            (model, window) = (opened.model, opened)
            opened.close()
        }
        try await s.until { model == nil && window == nil }
    }

    @Test func aWindowMayCloseWhileAllIsReplaced() async throws {
        let s = try await Scene()
        weak var model: DocumentModel?
        do {
            let window = try await s.loaded(Self.conf, "example.conf")
            let view = window.model.view
            view.insertText(String(repeating: "a b\n", count: 1 << 20), replacementRange: NSRange(location: 0, length: view.length))
            window.model.find.open(replacing: true)
            window.model.find.query = "a"
            try await s.until { window.model.find.total == 1 << 20 }
            model = window.model
            try await s.press("document-replace-all", in: window)
            try await Task.sleep(for: .milliseconds(20))
            window.close()
        }
        try await s.until { model == nil }
    }

    @Test func aLockHidesTheDocumentAndKeepsTheText() async throws {
        let s = try await Scene(password: true)
        let window = try await s.loaded(Self.conf, "example.conf")
        let view = window.model.view
        type("# mine\n", in: window)
        view.setSelectedRange(NSRange(location: 3, length: 4))
        window.model.find.open(replacing: true)
        window.model.find.query = "server"
        try await s.until { window.model.find.total != nil }
        let (text, selection) = (view.string, view.selectedRange())
        await s.fixture.model.lockApp()
        try await s.until { AX.find("document-unlock", in: window) != nil && window.title == "Rokan" }
        #expect(view.window == nil && window.sharingType == .none)
        let shown = AX.texts(in: window).joined(separator: "\n")
        #expect(!["example", "nginx", "server", "mine"].contains { shown.contains($0) })
        #expect(try !s.key(Key.s, in: window) && !s.key(Key.f, in: window) && s.key(Key.w, in: window))
        #expect(s.documents.windows.count == 1 && window.attachedSheet == nil)
        try await s.press("document-unlock", in: window)
        #expect(s.unlocks.value == 1)

        await s.fixture.model.unlock(password: "pw")
        try await s.until { view.window === window && window.title == "example.conf" }
        #expect(view.string == text && view.selectedRange() == selection && window.model.state.dirty && window.sharingType == .readOnly)
        view.undoManager?.undo()
        #expect(view.string == String(text.dropFirst(7)))
    }

    @Test func aLockTakesTheOpenMenuAway() async throws {
        let s = try await Scene(password: true)
        let window = try await s.loaded(Self.conf, "example.conf")
        let view = window.model.view
        try await s.until { view.window === window }
        view.showActions([.choice(title: "entry", checked: false) {}], title: "menu", at: NSPoint(x: 200, y: 200))
        try await s.until { AX.texts(in: window).contains("entry") }
        await s.fixture.model.lockApp()
        try await s.until { AX.find("document-unlock", in: window) != nil }
        #expect(!AX.texts(in: window).contains("entry"))
    }

    @Test func aLockWhileLoadingIsMadeUpFor() async throws {
        let s = try await Scene(password: true)
        #expect(s.fixture.app.mockHold(call: "files_read"))
        let window = try await s.open("/home/mock/logs", "app.log")
        await s.fixture.model.lockApp()
        _ = s.fixture.app.mockRelease(call: "files_read")
        try await s.until { AX.find("document-unlock", in: window) != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(!window.model.loaded && window.model.view.length == 0)
        await s.fixture.model.unlock(password: "pw")
        try await s.until { window.model.loaded }
        #expect(window.model.view.string.utf8.count == 1_048_576)
    }

    @Test func aLineOfAMegabyteOpensAndTakesTyping() async throws {
        let s = try await Scene()
        let first = try await s.loaded(Self.conf, "example.conf")
        first.model.view.insertText(
            String(repeating: "function a(b){return b+1};", count: 40_000), replacementRange: NSRange(location: 0, length: first.model.view.length)
        )
        #expect(await first.model.save())
        first.close()
        let start = ContinuousClock.now
        let window = try await s.loaded(Self.conf, "example.conf")
        window.displayIfNeeded()
        let opening = start.duration(to: .now)
        let ready = ContinuousClock.now
        type("x", in: window, at: 5)
        window.displayIfNeeded()
        let typing = ready.duration(to: .now)
        #expect(window.model.view.starts == [0])
        #expect(opening < .seconds(5))
        #expect(typing < .milliseconds(500))
        #expect(window.model.view.frame.height > 10_000)
    }

    @Test func anEmptyFileTakesText() async throws {
        let s = try await Scene()
        for text in ["", "a\n"] {
            let window = try await s.loaded(Self.conf, "example.conf")
            let view = window.model.view
            view.insertText(text, replacementRange: NSRange(location: 0, length: view.length))
            window.displayIfNeeded()
            #expect(await window.model.save())
            window.close()
            let again = try await s.loaded(Self.conf, "example.conf")
            #expect(again.model.view.string == text && again.model.place == L("document-cursor", ["line": "1", "column": "1"]))
            again.close()
        }
    }

    @Test func findMarksAndReplacesInTheText() async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        let (find, view, before) = (window.model.find, window.model.view, window.model.view.string)
        #expect(try s.key(Key.f, [.command, .option], in: window))
        find.query = "FASTCGI"
        try await s.until { find.position == "1/2" }
        #expect(view.matches.count == 2 && view.selectedRange() == view.matches[0])
        #expect(try s.key(Key.g, in: window))
        try await s.until { find.position == "2/2" }
        #expect(try s.key(Key.g, [.command, .shift], in: window))
        try await s.until { find.position == "1/2" }
        await find.next(forward: false)
        #expect(find.position == "2/2")
        find.replacement = "uwsgi"
        await find.replace()
        #expect(find.position == "1/1")
        await find.replaceAll()
        #expect(!view.string.contains("fastcgi") && view.string.contains("include uwsgi_params;"))
        try await s.until { find.position == L("ui-search-no-match") }
        view.undoManager?.undo()
        view.undoManager?.undo()
        #expect(view.string == before)
        view.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(!find.isOpen && view.matches.isEmpty)
        find.query = "location"
        view.setSelectedRange(NSRange())
        for position in ["1/3", "2/3"] {
            #expect(try s.key(Key.g, in: window))
            try await s.until { find.position == position }
            try await Task.sleep(for: .milliseconds(20))
            #expect(find.position == position)
        }
        #expect(try s.key(Key.g, in: window))
        try await s.until { find.position == "3/3" }
        view.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        #expect(try s.key(Key.g, in: window))
        try await s.until { find.position == "1/3" }
    }

    @Test func goToTakesALineOrAPercentage() async throws {
        let s = try await Scene()
        let window = try await s.loaded(Self.conf, "example.conf")
        let model = window.model
        #expect(try s.key(Key.l, in: window))
        func field() -> NSTextField? {
            window.contentView?.testDescendants.first { $0.accessibilityIdentifier() == "document-goto" } as? NSTextField
        }
        try await s.until { field() != nil }
        try await Task.sleep(for: .milliseconds(200)) // the popover takes the focus once it is up
        #expect(field()?.currentEditor() != nil)
        let rows = model.view.starts.count + (model.view.open ? 1 : 0)
        let half = Int((Double(rows - 1) / 2).rounded()) + 1
        for (target, line) in [("8", 8), ("999", rows), ("0%", 1), ("50 %", half), ("100%", rows)] {
            model.goingTo = true
            model.target = target
            await model.go()
            #expect(!model.goingTo && model.place == L("document-cursor", ["line": String(line), "column": "1"]))
        }
        model.goingTo = true
        model.target = "0"
        await model.go()
        #expect(model.goingTo && model.targetProblem == L("document-goto-invalid"))
    }

    @Test func theGutterIsDrawnOnItsOwn() async throws {
        let s = try await Scene()
        let view = try await s.loaded(Self.conf, "example.conf").model.view
        let (manager, container) = (try #require(view.layoutManager), try #require(view.textContainer))
        let gutter = { (row: NSRect) in
            let area = NSRect(x: 0, y: row.minY + view.textContainerOrigin.y, width: view.textContainerOrigin.x - view.numberGap, height: row.height)
            let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: area))
            view.cacheDisplay(in: area, to: bitmap)
            return try #require(bitmap.tiffRepresentation)
        }
        let last = {
            manager.ensureLayout(for: container)
            return try gutter(manager.extraLineFragmentRect)
        }
        let numbered = try last()
        view.firstNumber = nil
        let blank = try last()
        #expect(view.open && numbered != blank)
        (view.firstNumber, view.atEnd) = (1, false)
        #expect(try last() == blank)
        view.atEnd = true
        view.string = ""
        #expect(try last() != blank)

        view.string = String(repeating: "a\n", count: 100_000)
        view.fitGutter()
        let top = NSRect(x: 0, y: 0, width: 1, height: 20)
        let first = try gutter(top)
        view.atEnd = false
        #expect(try first == gutter(top))
        view.firstNumber = nil
        #expect(try first != gutter(top))
    }

    @Test func aLargeFileIsReadInPartsThatJoin() async throws {
        let s = try await Scene()
        let window = try await s.open(Self.logs, "access.log")
        let (model, view) = (window.model, window.model.view)
        let number = { (line: Int) -> Int? in
            let text = (view.string as NSString).substring(with: view.line(at: view.starts[line]))
            return text.firstRange(of: "/orders/").flatMap { Int(text[$0.upperBound...].prefix(15)) }
        }
        try await s.until { view.length > 0 }
        #expect(view.firstNumber == 1 && number(0) == 0 && !view.isEditable && !view.atEnd)
        try await s.until { AX.find("document-read-only", in: window) != nil }
        #expect(AX.find("document-save", in: window) == nil)
        for forward in [true, false] {
            for _ in 0..<40 {
                let (first, length) = (try #require(number(0)), view.length)
                view.scroll(NSPoint(x: 0, y: forward ? view.frame.maxY - view.visibleRect.height - 40 : 40))
                let top = try #require(number(view.lineIndex(at: view.top.character)))
                try await s.until { number(0) != first || view.length > length || (!forward && first == 0) }
                #expect(abs(try #require(number(view.lineIndex(at: view.top.character))) - top) <= 1)
                #expect(view.length <= 16 << 20)
                let whole = view.length / 64
                #expect(view.starts.count == whole && number(whole - 1) == number(0)! + whole - 1 && number(whole / 2) == number(0)! + whole / 2)
                #expect(view.firstNumber == number(0)! + 1)
            }
            #expect(forward ? number(0)! >= 20 << 14 : number(0) == 0)
        }

        view.doCommand(by: #selector(NSResponder.moveToEndOfDocument(_:)))
        let last = Int(model.state.size / 64)
        try await s.until { view.starts.count > 1 && number(view.starts.count - 2) == last - 1 }
        try await s.until { view.atEnd }
        #expect(view.firstNumber == nil && ["99%", "100%"].contains { model.place.hasPrefix($0) })
        model.goingTo = true
        model.target = "300000"
        await model.go()
        try await s.until { number(view.lineIndex(at: view.selectedRange().location)) == 299_999 }
        model.goingTo = true
        model.target = "50%"
        await model.go()
        try await s.until { abs((number(view.lineIndex(at: view.top.character)) ?? 0) - last / 2) < 100 && model.place.hasPrefix("50%") }

        #expect(try s.key(Key.f, in: window))
        for target in [last / 2 + 100_000, last / 2 + 100_002] {
            model.find.query = String(format: "/orders/%015d", target)
            await model.find.next()
            try await s.until { !model.find.searching && (view.string as NSString).substring(with: view.selectedRange()) == model.find.query }
            #expect(number(view.lineIndex(at: view.selectedRange().location)) == target)
        }
        model.find.query = "Orders/"
        #expect(model.find.position == nil && !model.find.searching)
    }

    @Test func theRowsOnScreenStayWhenTheirPartWasToGo() async throws {
        let s = try await Scene()
        let window = try await s.open(Self.logs, "access.log")
        let (view, app) = (window.model.view, s.fixture.app)
        let top = { (view.string as NSString).substring(with: view.line(at: view.top.character)) }
        let scroll = { (end: Bool) in view.scroll(NSPoint(x: 0, y: end ? view.frame.maxY - view.visibleRect.height - 40 : 40)) }
        try await s.until { view.length > 0 }
        while view.length < 16 << 20 || view.firstNumber == 1 {
            let (length, number) = (view.length, view.firstNumber)
            scroll(true)
            try await s.until { view.length > length || view.firstNumber != number }
        }
        let (calls, number) = (app.mockCalls(call: "files_read"), view.firstNumber)
        #expect(app.mockHold(call: "files_read"))
        scroll(true)
        try await s.until { app.mockCalls(call: "files_read") == calls + 1 }
        scroll(false)
        let shown = top()
        #expect(app.mockRelease(call: "files_read"))
        try await s.until { view.firstNumber != number }
        #expect(top() == shown && view.firstNumber! < number! && view.length <= 16 << 20)
    }

    @Test func aPartOfALargeFileDoesNotReplaceTheSmallOne() async throws {
        let s = try await Scene()
        let window = try await s.open(Self.logs, "access.log")
        let (view, app, path) = (window.model.view, s.fixture.app, Self.logs + "/access.log")
        let put = { (size: UInt64) in
            #expect(app.mockPut(connection: Fixture.Showcase.hosts[0], path: path, entry: .file(size: size, modified: size, mode: 0o644)))
        }
        try await s.until { view.length > 0 }
        let calls = app.mockCalls(call: "files_read")
        #expect(app.mockHold(call: "files_read"))
        view.doCommand(by: #selector(NSResponder.moveToEndOfDocument(_:)))
        try await s.until { app.mockCalls(call: "files_read") >= calls + 1 }
        put(640)
        await window.model.reload(asking: AnsweringConfirmer(true))
        try await s.until { window.model.loaded && !window.model.state.partial }
        type("# mine\n", in: window)
        let text = view.string
        put(3_435_973_836)
        #expect(app.mockRelease(call: "files_read"))
        try await Task.sleep(for: .milliseconds(200))
        #expect(view.string == text && text.utf8.count == 647)
    }

    @Test func aJumpEndsASearchOnTheHost() async throws {
        let s = try await Scene()
        let window = try await s.open(Self.logs, "access.log")
        let (model, view, app) = (window.model, window.model.view, s.fixture.app)
        try await s.until { view.length > 0 }
        let row = { (view.string as NSString).substring(with: view.line(at: view.selectedRange().location)) }
        model.find.open(replacing: false)
        model.find.query = "/orders/000000000400000"
        let calls = app.mockCalls(call: "files_read")
        #expect(app.mockHold(call: "files_read"))
        await model.find.next()
        try await s.until { app.mockCalls(call: "files_read") == calls + 1 }
        model.goingTo = true
        model.target = "300000"
        await model.go()
        _ = app.mockRelease(call: "files_read")
        #expect(!model.find.searching && model.targetProblem == nil)
        try await s.until { row().contains("/orders/000000000299999") }
        try await Task.sleep(for: .milliseconds(200))
        #expect(row().contains("/orders/000000000299999") && !model.find.searching)
    }

    @Test func aLargeFileThatShrankIsLoadedAgainFromTheStart() async throws {
        let s = try await Scene()
        let window = try await s.open("/home/mock", "backup.tar.gz")
        let (model, view) = (window.model, window.model.view)
        try await s.until { view.length > 0 }
        view.doCommand(by: #selector(NSResponder.moveToEndOfDocument(_:)))
        try await s.until { model.place.hasPrefix("99%") || model.place.hasPrefix("100%") }
        try await s.replaceOnHost("backup.tar.gz", with: "notes.txt", in: "/home/mock")
        model.goingTo = true
        model.target = "50%"
        await model.go()
        try await s.until { AX.find("document-failed", in: window) != nil }
        #expect(AX.texts(in: window).contains(L("document-shrunk")))
        #expect(view.length == 0 && !model.goingTo && model.parts.problem == nil && AX.find("document-position", in: window) == nil)
        try await s.press("document-retry", in: window)
        try await s.until { model.loaded }
        #expect(view.length == 12 && view.firstNumber == 1 && view.isEditable && !model.state.partial)
    }

    @Test func aLockDuringAJumpIsMadeUpFor() async throws {
        let s = try await Scene(password: true)
        let window = try await s.open(Self.logs, "access.log")
        let (model, view) = (window.model, window.model.view)
        try await s.until { view.length > 0 }
        #expect(s.fixture.app.mockHold(call: "files_read"))
        view.doCommand(by: #selector(NSResponder.moveToEndOfDocument(_:)))
        try await Task.sleep(for: .milliseconds(50))
        await s.fixture.model.lockApp()
        _ = s.fixture.app.mockRelease(call: "files_read")
        try await s.until { AX.find("document-unlock", in: window) != nil }
        await s.fixture.model.unlock(password: "pw")
        try await s.until { view.window != nil && model.place.hasPrefix("99%") }
        #expect(model.parts.problem == nil)
    }
}
