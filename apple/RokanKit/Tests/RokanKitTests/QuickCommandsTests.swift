import AppKit
import Carbon.HIToolbox
import RokanCore
import RokanTerminal
@testable import RokanKit
@testable import RokanViews
import Testing

@MainActor struct QuickCommandsTests {
    @Test func commandPanelOpensTheNewCommandEditor() async throws {
        let scene = try await ShellScene.make(page: .terminal)
        defer { scene.close() }
        await scene.window.editLayout(page: "terminal", panels: Panels.terminal, settings: scene.settings, .activate(panel: "commands"))
        try await scene.until { scene.field("quick-filter") != nil }
        scene.window.openQuickCommands(app: scene.fixture.model, adding: true)
        try await scene.until { !scene.window.addingQuickCommand }
        #expect(scene.window.settingsCategory == .quickCommands)
        try await scene.until { (scene.frame.firstResponder as? NSTextView)?.isFieldEditor == true }
    }

    @Test func groupsFollowEveryEdit() async throws {
        let scene = try await ShellScene.make()
        defer { scene.close() }
        scene.window.settingsCategory = .quickCommands
        scene.fixture.model.page = .settings
        let settings = scene.settings
        try await settings.saveQuickCommand(id: nil, name: "disk", command: "df -h", group: "tools", click: .execute)
        try await settings.saveQuickCommand(id: nil, name: "memory", command: "free -m", group: "", click: .fill)
        let disk = try #require(settings.quickGroups.first?.items.first)
        let memory = try #require(settings.quickGroups.last?.items.first)
        #expect(disk.click == .execute && memory.click == .fill)
        #expect(settings.quickGroups(matching: "DÍSK").map(\.items) == [[disk]])
        await #expect(throws: (any Error).self) { try await settings.moveQuickCommand(id: memory.id, target: disk.id) }
        try await settings.saveQuickCommand(id: nil, name: "cpu", command: "top", group: "tools", click: .fill)
        let cpu = try #require(settings.quickGroups.first?.items.last)
        try await settings.moveQuickCommand(id: cpu.id, target: disk.id)
        #expect(settings.quickGroups.map(\.items) == [[cpu, disk], [memory]])
        try await settings.deleteQuickCommand(id: cpu.id)
        try await settings.deleteQuickCommand(id: memory.id)
        #expect(settings.quickGroups.map(\.items) == [[disk]])
    }

    @Test func cachedTerminalCountsQuickInputAndIgnoresHeldReturn() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total > 0 }
        let host = try #require(stores.hosts.commandTargets().first)
        let window = WindowState()
        let peer = stores.sessions.connect(connection: host.id)
        let id = stores.sessions.connect(connection: host.id)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.filter { $0.status == .connected }.count == 2 }
        let sessions = stores.sessions.snapshot.sessions
        let current = try #require(sessions.first { $0.id == id })
        let cache = window.terminals(store: stores.sessions, transfers: stores.transfers, model: fixture.model, registry: ShortcutRegistry())
        let view = cache.view(for: current)
        #expect(stores.sessions.setSyncTargets(Dictionary(uniqueKeysWithValues: sessions.map { ($0.id, $0.syncTarget) })))
        func output(_ id: String) -> String { String(decoding: fixture.app.mockOutbound(session: id), as: UTF8.self) }
        _ = output(peer)
        _ = output(id)
        let before = view.typed
        func apply(_ line: String, click: QuickClick = .fill) {
            #expect(window.applyQuickCommand(line, click: click, store: stores.sessions, commands: stores.commands, settings: fixture.model.settings) == nil)
        }
        apply("df -h")
        #expect(view.typed == before + 1)
        #expect(output(id) == "df -h")
        #expect(output(peer) == "df -h")
        func enter(repeating: Bool) throws -> NSEvent {
            try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: 0, context: nil,
                characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: repeating, keyCode: UInt16(kVK_Return)
            ))
        }
        view.keyDown(with: try enter(repeating: true))
        #expect(output(id).isEmpty && output(peer).isEmpty)
        for draft in ["first\nsecond", "first\rsecond", "\u{1B}x", "test\t"] {
            apply(draft)
            #expect(window.commandBar.text == draft)
            #expect(view.typed == before + 1)
            #expect(output(id).isEmpty)
        }
        view.keyDown(with: try enter(repeating: false))
        #expect(output(id) == "\r")
        #expect(output(peer) == "\r")
        stores.sessions.setReceiving(session: current, on: false)
        apply("id")
        #expect(output(peer) == "id" && output(id).isEmpty)
        apply("pwd", click: .execute)
        #expect(output(peer) == "pwd\r" && output(id).isEmpty)
        stores.sessions.setSyncTargets([:])
        apply("ls", click: .execute)
        #expect(output(id) == "ls\r" && output(peer).isEmpty)
        apply("echo \u{AD}")
        #expect(output(id) == "echo \u{AD}", "An invisible character is no control character")
        #expect(stores.sessions.setSyncTargets([id: current.syncTarget]))
        stores.sessions.setReceiving(session: current, on: false)
        window.commandBar.text = "draft"
        let refused = window.applyQuickCommand(
            "first\nsecond", click: .fill, store: stores.sessions, commands: stores.commands, settings: fixture.model.settings
        )
        #expect(refused == L("ui-command-none-sent") && window.commandBar.text == "draft", "Nobody receives, so the draft stays")
        #expect(fixture.model.batchRuns.isEmpty)
    }
}
