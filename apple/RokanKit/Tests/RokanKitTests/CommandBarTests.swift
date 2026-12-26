import AppKit
import RokanCore
import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import Testing

private final class PartlySent: Commands, @unchecked Sendable {
    override func state() -> CommandsSnapshot { CommandsSnapshot(entries: [], error: nil) }
    override func send(session: String?, line: String, click: QuickClick) -> CommandDelivery {
        CommandDelivery(sent: true, toBar: false, message: "partly sent")
    }
}

@MainActor @Suite(.serialized) struct CommandBarTests {
    private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let a: String
        let b: String

        func out(_ id: String) -> String {
            String(decoding: fixture.app.mockOutbound(session: id), as: UTF8.self)
        }
    }

    private func scene() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        let connection = try await fixture.firstConnectionID
        let a = stores.sessions.connect(connection: connection)
        let b = stores.sessions.connect(connection: connection)
        let status = { (id: String) in stores.sessions.snapshot.sessions.first { $0.id == id }?.status }
        try await fixture.waitUntil { status(a) == .connected && status(b) == .connected }
        #expect(fixture.app.mockDisconnect(session: b))
        try await fixture.waitUntil {
            if case .disconnected = status(b) { return true }
            return false
        }
        _ = fixture.app.mockOutbound(session: a)
        return Scene(fixture: fixture, stores: stores, a: a, b: b)
    }

    @Test func onlyASentLineLeavesTheBar() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = CommandBarModel()
        for session in [nil, s.b] {
            model.text = "ls"
            model.submit(session: session, commands: s.stores.commands)
            #expect(model.text == "ls" && model.status == L("ui-command-none-sent"))
        }
        model.text = "a\nb"
        #expect(model.status == nil)
        model.submit(session: s.a, commands: s.stores.commands)
        #expect(model.text == "a\nb" && model.status == L("command-control-characters"))
        model.text = "mark"
        model.submit(session: s.a, commands: s.stores.commands)
        #expect(s.out(s.a) == "mark\r" && model.text.isEmpty && model.status == nil)
        model.text = "uptime"
        model.submit(session: s.a, commands: CommandsStore(commands: PartlySent(noHandle: .init()), bridge: s.fixture.bridge))
        #expect(model.text.isEmpty && model.status == "partly sent")
    }

    @Test(arguments: ["uname -a", "first", "ls"]) func sentLinesAreClearedEvenIfHistoryFails(line: String) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = CommandBarModel()
        let fail = line == "ls"
        if fail { s.fixture.app.mockFailNext(call: MockCall.recordCommand) }
        model.text = line
        model.submit(session: s.a, commands: s.stores.commands)
        #expect(model.text.isEmpty && model.status == nil)
        if line == "first" { model.text = "second draft" }
        try await s.fixture.waitUntil {
            let history = s.stores.commands.snapshot
            return fail ? history.error != nil : history.entries.first?.line == line
        }
        #expect(s.out(s.a) == line + "\r")
        if line == "first" { #expect(model.text == "second draft") }
    }

    @Test func fillingStartsANewLineAndAsksForFocus() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let model = CommandBarModel()
        for line in ["a", "b"] {
            model.text = line
            model.submit(session: s.a, commands: s.stores.commands)
            try await s.fixture.waitUntil { s.stores.commands.snapshot.entries.first?.line == line }
        }
        func recall(older: Bool, _ expected: String) {
            model.recall(older: older, commands: s.stores.commands)
            #expect(model.text == expected)
        }
        model.text = "draft"
        recall(older: true, "b")
        recall(older: true, "a")
        model.fill("df -h")
        #expect(model.text == "df -h" && model.focusOnAppear)
        model.appeared()
        #expect(!model.focusOnAppear)
        recall(older: true, "b")
        recall(older: false, "df -h")
    }

    @Test func aRepeatedReturnDoesNotSubmit() {
        let key = { (repeated: Bool) in
            NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: repeated, keyCode: 36
            )
        }
        #expect(!CommandBar.submits(on: key(true)) && CommandBar.submits(on: key(false)))
        #expect(CommandBar.submits(on: nil))
    }

    @Test func placeholderNamesTheDestination() {
        let sessions = [SessionView.sample("a", receiving: true), SessionView.sample("b", receiving: true), SessionView.sample("c", receiving: true), SessionView.sample("d", receiving: false)]
        let snapshot = { (all: Bool) in SessionsSnapshot(tabs: [], active: nil, focused: nil, ending: nil, sessions: sessions, syncInput: all) }
        #expect(CommandBar.placeholder(snapshot: snapshot(false)) == L("ui-command-bar-placeholder"))
        #expect(CommandBar.placeholder(snapshot: snapshot(true)) == labelCount(id: "ui-command-bar-placeholder-all", n: 3))
    }

    private func withPage(_ check: (SearchTests.Page, SettingsStore, String) async throws -> Void) async throws {
        let p = try await SearchTests.Page.make()
        defer { p.fixture.model.shutdown() }
        try await check(p, p.fixture.model.settings, p.open(fed: ""))
    }

    private func waitForFocus(_ p: SearchTests.Page) async throws {
        try await p.fixture.waitUntil {
            p.update()
            return CommandBar.holdsFocus(in: p.window)
        }
    }

    @Test(arguments: [false, true]) func hidingCommandBarStopsSync(syncOnly: Bool) async throws {
        try await withPage { p, settings, a in
            if syncOnly {
                await p.state.setCommandBar(false, settings: settings).value
            } else {
                p.state.commandBar.focus()
                try await waitForFocus(p)
                p.state.focusTerminal(SessionView.sample("elsewhere", receiving: false))
                #expect(CommandBar.holdsFocus(in: p.window))
            }
            p.store.setSyncTargets([a: try #require(p.store.focusedSession).syncTarget])
            #expect(TerminalToolbar.selected(.commandBar, snapshot: p.store.snapshot, settings: settings.snapshot))
            let hiding = TerminalToolbar.toggleCommandBar(store: p.store, settings: settings, window: p.state)
            #expect(!p.store.snapshot.syncInput)
            await hiding.value
            #expect(!settings.snapshot.commandBar && !p.store.snapshot.syncInput)
            guard !syncOnly else { return }
            #expect((p.window.firstResponder as? TerminalView)?.sessionID == a)
            await TerminalToolbar.toggleCommandBar(store: p.store, settings: settings, window: p.state).value
            #expect(settings.snapshot.commandBar && !p.store.snapshot.syncInput)
        }
    }

    @Test func focusAndSubmissionFollowTheActiveTab() async throws {
        try await withPage { p, settings, a in
            let first = try #require(p.store.activeTab).id
            let b = try await p.open(fed: "")
            let second = try #require(p.store.activeTab).id
            p.store.selectTab(tab: first)
            await settings.setCommandBar(false)
            p.update()
            #expect(!CommandBar.holdsFocus(in: p.window))
            let key = try #require(WindowState.layoutPage(.terminal))
            p.state.maximized.insert(key)
            await p.state.focusCommandBar(settings: settings)
            #expect(!p.state.maximized.contains(key))
            try await waitForFocus(p)
            p.store.selectTab(tab: second)
            p.update()
            #expect(CommandBar.holdsFocus(in: p.window))
            let editor = try #require(p.window.firstResponder as? NSTextView)
            editor.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
            #expect((p.window.firstResponder as? TerminalView)?.sessionID == b)

            p.store.selectTab(tab: first)
            p.state.commandBar.focus()
            try await waitForFocus(p)
            let focused = try #require(p.window.firstResponder as? NSTextView)
            let out = { (id: String) in String(decoding: p.fixture.app.mockOutbound(session: id), as: UTF8.self) }
            _ = (out(a), out(b))
            p.state.commandBar.text = "pwd"
            p.store.selectTab(tab: second)
            focused.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            #expect(out(b) == "pwd\r", "Send to the newly focused tab")
            p.store.selectTab(tab: first)
            p.state.commandBar.text = "mark"
            focused.doCommand(by: #selector(NSResponder.insertNewline(_:)))
            #expect(out(a) == "mark\r")
        }
    }

    @Test func aFailedVisibilitySaveShows() async throws {
        try await withPage { p, settings, a in
            p.fixture.app.mockFailNext(call: MockCall.saveSettings)
            await TerminalToolbar.toggleCommandBar(store: p.store, settings: settings, window: p.state).value
            #expect(p.state.layoutStatus.error?.isEmpty == false && !settings.snapshot.commandBar)
            #expect((p.window.firstResponder as? TerminalView)?.sessionID == a)
            p.fixture.app.mockFailNext(call: MockCall.saveSettings)
            await p.state.focusCommandBar(settings: settings)
            #expect(p.state.layoutStatus.error?.isEmpty == false && settings.snapshot.commandBar)
            try await waitForFocus(p)
            await TerminalToolbar.toggleCommandBar(store: p.store, settings: settings, window: p.state).value
            #expect(p.state.layoutStatus.error == nil)
        }
    }
}
