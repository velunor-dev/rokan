import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct CommandHistoryTests {
    @Test func terminalHistoryOpensInOrderAndFillsWithoutSending() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let a = stores.sessions.connect(connection: try await fixture.firstConnectionID)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.first { $0.id == a }?.status == .connected }
        #expect(stores.commands.commands.send(session: a, line: "uptime", click: .execute).sent)
        try await fixture.waitUntil { stores.commands.snapshot.entries.count == 1 }
        let samples = Array(ShellScene.samples.prefix(1))
        let list = { (page: AppPage) in
            Panels.list(
                page: page, activity: stores.activity, hosts: stores.hosts, forwards: stores.forwards, transfers: stores.transfers,
                commands: stores.commands, files: stores.files, samples: samples
            )
        }
        let panel = try #require(list(.terminal).first { $0.id == "command-history" })
        #expect(panel.dock == .bottom && panel.title == L("ui-command-history"))
        #expect(panel.summary == "1")
        for page in [AppPage.overview, .transfers, .forwards, .settings] {
            #expect(!list(page).contains { $0.id == "command-history" })
        }
        let settings = fixture.model.settings
        await WindowState().showCommandHistory(settings: settings)
        let layout = try #require(settings.layout(page: "terminal"))
        #expect(layout.bottom.panels == ["files", "transfers", "forwards", "command-history"])
        #expect(layout.bottom.active == "command-history" && !layout.bottom.collapsed)
        #expect(layout.trailing.panels == ["monitor", "processes", "system", "commands"])

        let window = WindowState()
        _ = fixture.app.mockOutbound(session: a)
        let bar = window.commandBar
        let key = try #require(WindowState.layoutPage(.terminal))
        window.maximized.insert(key)
        let requests = bar.requests
        let line = "df -h"
        await window.fillCommandBar(line, settings: fixture.model.settings)
        #expect(!window.maximized.contains(key) && bar.text == "df -h")
        #expect(bar.requests > requests)
        bar.text = "mark"
        bar.submit(session: a, commands: stores.commands)
        #expect(String(decoding: fixture.app.mockOutbound(session: a), as: UTF8.self) == "mark\r", "Only the explicitly submitted command is sent")
    }

    @Test(arguments: [("files", Dock.bottom), ("files", .trailing), ("command-history", .bottom)])
    func openingPanelExpandsItsDock(id: String, dock: Dock) async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings, window = WindowState()
        await window.editLayout(page: "terminal", panels: [PanelSlot(id: id, dock: dock)], settings: settings, .toggle(dock: dock))
        if id == "files" { await window.showFiles(settings: settings) }
        else { await window.showCommandHistory(settings: settings) }
        let layout = try #require(settings.layout(page: "terminal"))
        #expect(layout[dock].active == id && !layout[dock].collapsed)
        guard id == "files" else { return }
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        await window.showFiles(settings: settings)
        #expect(window.layoutStatus.error != nil)
    }

    @Test(arguments: [false, true]) func newerDraftWinsWhileOpening(typed: Bool) async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let window = WindowState()
        await window.setCommandBar(false, settings: settings).value
        #expect(!settings.snapshot.commandBar)
        let picking = Task {
            await window.fillCommandBar("first", settings: settings)
        }
        if typed {
            await Task.yield()
            window.commandBar.text = "draft"
        } else {
            let second = Task { await window.fillCommandBar("second", settings: settings) }
            await second.value
        }
        await picking.value
        #expect(window.commandBar.text == (typed ? "draft" : "second"))
        #expect(settings.snapshot.commandBar)
    }

    @Test(arguments: [false, true]) func clearHistoryAfterDeleteOrLoadFailure(unreadable: Bool) async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let commands = stores.commands
        if unreadable {
            try await fixture.waitUntil { fixture.app.mockCalls(call: MockCall.commands) > 0 }
            fixture.app.mockFailNext(call: MockCall.commands)
            await commands.reload()
            #expect(commands.snapshot.error != nil && commands.snapshot.entries.isEmpty)
            #expect(CommandHistoryPanel.showsClear(commands.snapshot))
        } else {
            let a = stores.sessions.connect(connection: try await fixture.firstConnectionID)
            try await fixture.waitUntil { stores.sessions.snapshot.sessions.first { $0.id == a }?.status == .connected }
            for line in ["one", "two"] { _ = commands.commands.send(session: a, line: line, click: .execute) }
            try await fixture.waitUntil { commands.snapshot.entries.count == 2 }
            await commands.delete(id: try #require(commands.snapshot.entries.first).id)
            #expect(commands.snapshot.entries.count == 1)
        }
        await commands.clear()
        #expect(commands.snapshot.entries.isEmpty && commands.snapshot.error == nil)
        #expect(!CommandHistoryPanel.showsClear(commands.snapshot))
    }
}
