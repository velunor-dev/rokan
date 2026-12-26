// Hosted lock tests cover disclosure, input routing and races with unlock. Inject private event centers and
// idle time. Keep Command-V out of the main menu and give the cached terminal a private pasteboard.
// Activation can change between tests. Set or clear focus explicitly because an inactive host cannot rely on
// SwiftUI's initial focus. Focus after a real lock still needs a manual check.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct LockHostTests {
    static let password = "test-password"
    static let shown = ["group-0", "db-1", "cache-2", "web-3", "10.0.0."]
    static let downloads = FileManager.default.temporaryDirectory.appending(path: "rokan-lock-host-tests").path

    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let window: NSWindow
        let board: NSPasteboard

        var model: AppModel { fixture.model }
        var state: WindowState { delegate.windowController!.state }

        static func make(_ scenario: MockScenario = .locked) async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(scenario)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let board = NSPasteboard(name: NSPasteboard.Name("rokan-test-\(UUID().uuidString)"))
            let delegate = AppDelegate()
            delegate.present(
                fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, pasteboard: board.name,
                downloads: LockHostTests.downloads
            )
            AX.enable(true)
            let window = try #require(delegate.windowController?.window)
            window.setContentSize(NSSize(width: 1500, height: 800))
            return Scene(fixture: fixture, stores: stores, delegate: delegate, window: window, board: board)
        }

        func close() {
            window.endSheets()
            window.close()
            AX.enable(false)
            board.releaseGlobally()
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }

        func views<T: NSView>(_ type: T.Type) -> [T] { window.shown(type) }

        var field: NSSecureTextField? { views(NSSecureTextField.self).first }

        var editor: NSTextView? {
            guard let editor = field?.currentEditor() as? NSTextView, window.firstResponder === editor else { return nil }
            return editor
        }

        func terminal() -> TerminalView? { views(TerminalView.self).first }

        var texts: [String] {
            AX.all(in: window).flatMap { [AX.name($0), AX.value($0), AX.identifier($0) ?? ""] }
        }

        func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [], first: Bool = true, menu: Bool = true) {
            window.send(characters, keyCode: keyCode, modifiers: modifiers, menu: menu, first: first)
        }

        func focus() async throws {
            let field = try #require(field)
            _ = window.makeFirstResponder(field)
            try await until { editor != nil }
        }

        func lock() async throws {
            await model.lockApp()
            try await until { model.screen == .locked && field != nil }
            try await focus()
        }

        func unlock() async throws {
            await model.unlock(password: LockHostTests.password)
            try await until { model.screen == .shell }
        }
    }

    private func items(_ menu: NSMenu?) -> [NSMenuItem] {
        (menu?.items ?? []).flatMap { [$0] + items($0.submenu) }
    }

    private func lockItem() throws -> NSMenuItem {
        try #require(items(NSApp.mainMenu).first { $0.representedObject as? ShortcutAction == .lock })
    }

    private func valid(_ item: NSMenuItem) -> Bool {
        (item.target as? MenuTarget)?.validateMenuItem(item) ?? false
    }

    @Test func lockPageHidesTheShell() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked && AX.find("lock-password", in: s.window) != nil && s.field != nil }
        let texts = s.texts
        #expect(!texts.contains { text in Self.shown.contains { text.contains($0) } })
        #expect(!texts.contains { $0.hasPrefix("dock-") || $0.hasPrefix("sidebar") })
        #expect(s.terminal() == nil)
        #expect(s.window.sharingType == .none)
        try await s.unlock()
        try await s.until { s.texts.contains { text in Self.shown.contains { text.contains($0) } } }
    }

    @Test func typingWhileLockedReachesNothing() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked }
        try await s.unlock()
        try await s.until { s.model.page == .terminal && s.terminal().map { s.window.firstResponder === $0 } == true }
        let terminal = try #require(s.terminal())
        terminal.pasteboard = s.board
        s.board.clearContents()
        s.board.setString("pasted", forType: .string)
        let id = terminal.sessionID
        let (tabs, requests, bar) = (s.stores.sessions.snapshot.tabs.count, s.state.commandBar.requests, s.model.settings.snapshot.commandBar)
        _ = s.fixture.app.mockOutbound(session: id)
        s.state.toasts.show("Copied")
        try await s.lock()
        #expect(s.state.toasts.text == nil && s.state.toasts.panel == nil)

        let digits: [(String, UInt16)] = [("1", 18), ("2", 19), ("3", 20)]
        for (digit, code) in digits { s.key(digit, keyCode: code) }
        s.key("v", keyCode: 9, modifiers: .command, first: false, menu: false)
        terminal.paste(nil)
        for (letter, code) in [("l", UInt16(37)), ("w", 13), ("t", 17)] { s.key(letter, keyCode: code, modifiers: .command, first: false) }
        try await Task.sleep(for: .milliseconds(200))
        #expect(s.fixture.app.mockOutbound(session: id).isEmpty)
        #expect(s.stores.sessions.snapshot.tabs.count == tabs)
        #expect(s.state.commandBar.requests == requests && s.model.settings.snapshot.commandBar == bar)
        #expect(s.model.screen == .locked)
        #expect(s.editor?.string == "123")

        let shortcuts = items(NSApp.mainMenu).filter { $0.representedObject is ShortcutAction }
        #expect(!shortcuts.isEmpty)
        for item in shortcuts { #expect(valid(item) == (item.representedObject as? ShortcutAction == .lock), "\(item.title)") }
        let quit = try #require(items(NSApp.mainMenu).first { $0.action == #selector(NSApplication.terminate(_:)) })
        #expect(quit.target == nil && NSApp.target(forAction: #selector(NSApplication.terminate(_:))) != nil)

        let derived = s.fixture.app.mockCalls(call: MockCall.deriveRoot)
        s.key("\t", keyCode: 48)
        try await Task.sleep(for: .milliseconds(200))
        #expect(s.fixture.app.mockCalls(call: MockCall.deriveRoot) == derived)
        #expect(s.model.lock.locked)

        try await s.focus()
        let editor = try #require(s.editor)
        editor.selectAll(nil)
        editor.insertText(Self.password, replacementRange: NSRange(location: NSNotFound, length: 0))
        try await s.until {
            if s.model.lock.locked, !s.model.lock.unlocking { s.key("\r", keyCode: 36) }
            return !s.model.lock.locked
        }
        #expect(s.fixture.app.mockCalls(call: MockCall.deriveRoot) == derived + 1)
    }

    @Test func sleepAndScreenLockLock() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        await model.unlock(password: Self.password)
        try await fixture.waitUntil { !model.lock.locked && model.settings.snapshot.lockOnSleep }
        let (workspace, distributed) = (NotificationCenter(), NotificationCenter())
        let triggers = LockTriggers(model: model, workspace: workspace, distributed: distributed, idleSeconds: { 0 })
        let moments: [(NotificationCenter, Notification.Name)] = [
            (workspace, NSWorkspace.willSleepNotification), (workspace, NSWorkspace.screensDidSleepNotification),
            (distributed, Notification.Name("com.apple.screenIsLocked")),
        ]
        let post = { for (center, name) in moments { center.post(name: name, object: nil) } }
        for (center, name) in moments {
            let generation = model.lockGeneration
            center.post(name: name, object: nil)
            try await fixture.waitUntil { model.lock.locked }
            post()
            try await Task.sleep(for: .milliseconds(100))
            #expect(model.lockGeneration == generation + 1, "\(name.rawValue)")
            await model.unlock(password: Self.password)
            try await fixture.waitUntil { !model.lock.locked }
        }

        try await fixture.app.settings().setLockOnSleep(on: false)
        try await fixture.waitUntil { !model.settings.snapshot.lockOnSleep }
        post()
        try await Task.sleep(for: .milliseconds(200))
        #expect(!model.lock.locked)

        try await fixture.app.settings().setLockOnSleep(on: true)
        try await fixture.app.removePassword(current: Self.password)
        try await fixture.waitUntil { model.settings.snapshot.lockOnSleep && !model.lock.password }
        post()
        try await Task.sleep(for: .milliseconds(200))
        #expect(!model.lock.locked)
        withExtendedLifetime(triggers) {}
    }

    @Test func idleLocks() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        await model.unlock(password: Self.password)
        try await fixture.app.settings().setLockIdleMinutes(minutes: 5)
        try await fixture.waitUntil { !model.lock.locked && model.settings.snapshot.lockIdleMinutes == 5 }
        let idle = Box<TimeInterval>(299)
        let triggers = LockTriggers(model: model, workspace: NotificationCenter(), distributed: NotificationCenter()) { idle.value }
        triggers.check()
        try await Task.sleep(for: .milliseconds(200))
        #expect(!model.lock.locked)
        idle.value = 301
        triggers.check()
        try await fixture.waitUntil { model.lock.locked }
    }

    @Test func aTriggerDuringAnUnlockKeepsTheAppLocked() async throws {
        let fixture = try await Fixture.make(.locked)
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        try await app.settings().setLockIdleMinutes(minutes: 5)
        try await fixture.waitUntil { model.lock.locked && model.settings.snapshot.lockOnSleep && model.settings.snapshot.lockIdleMinutes == 5 }
        let workspace = NotificationCenter()
        let triggers = LockTriggers(model: model, workspace: workspace, distributed: NotificationCenter()) { 301 }
        let moments: [@MainActor () -> Void] = [
            { workspace.post(name: NSWorkspace.willSleepNotification, object: nil) }, { triggers.check() },
        ]
        for (index, moment) in moments.enumerated() {
            let (derived, locks) = (app.mockCalls(call: MockCall.deriveRoot), app.mockCalls(call: MockCall.lock))
            #expect(app.mockHold(call: MockCall.deriveRoot))
            let unlocking = Task { await model.unlock(password: Self.password) }
            try await fixture.waitUntil { app.mockCalls(call: MockCall.deriveRoot) == derived + 1 }
            moment()
            try await fixture.waitUntil { app.mockCalls(call: MockCall.lock) == locks + 1 }
            #expect(app.mockRelease(call: MockCall.deriveRoot))
            await unlocking.value
            try await fixture.waitUntil { !model.lock.unlocking }
            #expect(model.lock.locked, "moment \(index)")
            #expect(app.mockCalls(call: MockCall.installRoot) == 0, "moment \(index)")
        }
    }

    @Test func lockClosesWindowsAndPrompts() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked }
        try await s.unlock()
        let connection = try await s.fixture.firstConnectionID
        try await s.until { s.stores.sessions.snapshot.sessions.first?.status == .connected }
        let restored = try #require(s.stores.sessions.snapshot.sessions.first?.id)

        try await s.stores.editor.open(id: connection, group: nil).get()
        s.state.sheet = .editor
        try await s.until { s.window.attachedSheet != nil }
        try await s.lock()
        try await s.until { s.window.attachedSheet == nil && s.state.sheet == nil && !s.stores.editor.snapshot.open }
        try await s.unlock()

        let confirmer = try #require(s.delegate.confirmer)
        let confirming = Task {
            await confirmer.confirm(Confirmation(title: "t", message: "m", action: "a", cancel: "c", identifier: "lock-test"))
        }
        try await s.until { s.window.attachedSheet != nil }
        try await s.lock()
        #expect(await confirming.value == false)
        try await s.until { s.window.attachedSheet == nil }
        try await s.unlock()

        let prompts = try #require(s.delegate.promptPresenter)
        s.fixture.app.mockPromptNext(prompt: .password)
        _ = s.stores.sessions.connect(connection: connection)
        try await s.until { prompts.sheet != nil && s.window.attachedSheet != nil }
        try await s.lock()
        try await s.until { prompts.sheet == nil && s.window.attachedSheet == nil && s.stores.prompts.snapshot.pending.isEmpty }
        try await s.unlock()

        let conflicts = try #require(s.delegate.conflictPresenter)
        s.stores.sessions.focus(session: restored)
        try await s.until { s.stores.files.session == restored }
        guard case .ssh(let host, _)? = s.stores.sessions.snapshot.sessions.first(where: { $0.id == restored })?.target else {
            Issue.record("the restored session is not SSH")
            return
        }
        #expect(s.fixture.app.mockPut(connection: host, path: "/home/mock/notes.txt", entry: .file(size: 9, modified: 1, mode: 0o644)))
        #expect(await s.stores.files.open(session: restored).message == nil)
        #expect(await s.stores.files.refresh(session: restored).message == nil)
        try await s.until { s.stores.files.snapshot.status == .ready && s.stores.files.snapshot.shown > 0 }
        let place = try #require(s.stores.files.place)
        let file = try #require((0..<Int(s.stores.files.snapshot.shown)).lazy.compactMap { s.stores.files.row(at: $0) }.first { $0.name == "notes.txt" })
        #expect(await s.stores.transfers.download(at: place, rows: [file.id], to: Self.downloads).message == nil)
        try await s.until { s.fixture.app.mockTransfers() == 1 }
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .exists))
        try await s.until { conflicts.sheet != nil && s.window.attachedSheet === conflicts.sheet }
        try await s.lock()
        try await s.until { conflicts.sheet == nil && s.window.attachedSheet == nil }
        #expect(s.stores.transfers.snapshot.conflictCount > 0)
        try await s.unlock()
        try await s.until { conflicts.sheet != nil && s.window.attachedSheet === conflicts.sheet }
        #expect(prompts.sheet == nil && s.state.sheet == nil)
    }

    @Test func lockCancelsTheLinkQuestion() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked }
        try await s.unlock()
        let opened = Box<[URL]>([])
        let open = TerminalLinks.open
        TerminalLinks.open = { opened.value.append($0) }
        defer { TerminalLinks.open = open }
        let model = s.model
        TerminalLinks.handle("ssh://host", window: s.window) { model.lock.locked }
        try await s.until { s.window.attachedSheet != nil }
        try await s.lock()
        try await s.until { s.window.attachedSheet == nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(opened.value.isEmpty)
    }

    @Test func becomingKeyFocusesThePasswordField() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked && s.field != nil }
        _ = s.window.makeFirstResponder(nil)
        #expect(s.editor == nil)
        NotificationCenter.default.post(name: NSWindow.didBecomeKeyNotification, object: s.window)
        try await s.until { s.editor != nil }
    }

    @Test func lockClosesAContextMenu() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.model.screen == .locked }
        try await s.unlock()
        try await s.until { s.model.page == .terminal && s.terminal() != nil }
        let terminal = try #require(s.terminal())
        let point = terminal.convert(NSPoint(x: terminal.bounds.midX, y: terminal.bounds.midY), to: nil)
        let event = try #require(NSEvent.mouseEvent(
            with: .rightMouseDown, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: s.window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 0
        ))
        terminal.rightMouseDown(with: event)
        try await s.until { s.window.menuRows.map(AX.name) == [L("ui-terminal-copy"), L("ui-terminal-paste")] }
        await s.model.lockApp()
        try await s.until { s.model.lock.locked }
        try await s.until { s.window.actionMenu == nil }
    }

    @Test func lockMenuItemFollowsThePassword() async throws {
        let s = try await Scene.make(Fixture.populated)
        defer { s.close() }
        try await s.until { s.model.screen == .shell }
        #expect(!s.model.lock.password)
        #expect(!valid(try lockItem()))
        try await s.fixture.app.setPassword(current: nil, newPassword: Self.password)
        try await s.until { s.model.lock.password }
        let item = try lockItem()
        #expect(valid(item))
        _ = NSApp.sendAction(try #require(item.action), to: item.target, from: item)
        try await s.until { s.model.screen == .locked && s.field != nil }
        #expect(valid(try lockItem()))
    }
}
