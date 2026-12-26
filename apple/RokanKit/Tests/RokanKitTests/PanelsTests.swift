import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct PanelsTests {
    private let samples = ShellScene.samples

    private func panels(_ stores: Stores, _ page: AppPage, samples: [Panel] = []) -> [Panel] {
        Panels.list(
            page: page, activity: stores.activity, hosts: stores.hosts, forwards: stores.forwards, transfers: stores.transfers,
            commands: stores.commands, files: stores.files, samples: samples
        )
    }

    private func stores() async throws -> (Fixture, Stores) {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total && !stores.forwards.snapshot.loading }
        return (fixture, stores)
    }

    @Test func emptyOverviewHasNoBottomPanel() async throws {
        let (fixture, stores) = try await Fixture.stores(.firstRun)
        defer { fixture.model.shutdown() }
        #expect(panels(stores, .overview).map(\.id) == ["hosts"])
    }

    @Test func overviewAndTerminalOfferTheHostsPanel() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        for page in [AppPage.overview, .terminal] {
            let list = panels(stores, page)
            #expect(list.map(\.id) == (page == .terminal ? ["hosts", "files", "transfers", "forwards", "command-history", "monitor", "processes", "system", "commands"] : ["hosts", "overview-bottom"]))
            let hosts = try #require(list.first)
            #expect(hosts.dock == .leading)
            #expect(hosts.title == L("ui-panel-hosts"))
            #expect(hosts.icon == .hardDrives)
            #expect(hosts.summary == labelCount(id: "ui-panel-hosts-count", n: Fixture.Showcase.total))
            #expect(hosts.summary == "Hosts \(Fixture.Showcase.total)")
        }
    }

    @Test func theOverviewOffersTheSelectedHostsDetail() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { panels(stores, .overview) }
        #expect(list().map(\.id) == ["hosts", "overview-bottom"])
        let row = try #require(stores.hosts.row(at: 0))
        stores.hosts.selected = row
        #expect(list().map(\.id) == ["hosts", "overview-bottom", "host-detail"])
        let panel = try #require(list().last)
        #expect(panel.dock == .trailing)
        #expect(panel.title == L("ui-host-detail"))
        #expect(panel.summary == row.name)
        stores.hosts.selected = nil
        #expect(list().map(\.id) == ["hosts", "overview-bottom"])
    }

    @Test func theSidebarAndTheDetailDrawTheirOwnHeaders() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        stores.hosts.selected = stores.hosts.row(at: 0)
        #expect(stores.hosts.selected != nil)
        for page in [AppPage.overview, .terminal] {
            let list = panels(stores, page)
            let own = Set(list.filter(\.header).map(\.id))
            #expect(own == (page == .overview ? ["hosts", "overview-bottom", "host-detail"] : ["hosts"]))
        }
        let transfers = panels(stores, .transfers)
        #expect(transfers.filter(\.header).map(\.id) == ["transfers-filter"])
        let forwards = panels(stores, .forwards)
        #expect(forwards.filter(\.header).map(\.id) == ["forwards-filter"])
    }

    @Test func theTerminalPageAddsTheSamples() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { (page: AppPage) in panels(stores, page, samples: samples).map(\.id) }
        #expect(list(.terminal) == ["hosts", "files", "transfers", "forwards", "command-history", "monitor", "processes", "system", "commands", "sample-1", "sample-2"])
        #expect(list(.overview) == ["hosts", "overview-bottom"])
        let terminalOnly: Set = ["files", "transfers", "forwards", "command-history", "monitor", "processes", "system", "commands"]
        for page in [AppPage.overview, .transfers, .forwards, .settings] {
            #expect(terminalOnly.isDisjoint(with: list(page)))
        }
    }

    @Test func theTerminalPageOffersTheMonitorPanel() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { panels(stores, .terminal, samples: samples) }
        let panel = try #require(list().first { $0.id == "monitor" })
        #expect(panel.dock == .trailing)
        #expect(panel.title == L("ui-panel-monitor"))
        #expect(panel.icon == .gauge)
        #expect(panel.summary == nil)
        #expect(panel.count == 0)
    }

    @Test func theTerminalPageOffersTheProcessesPanel() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { panels(stores, .terminal, samples: samples) }
        let panel = try #require(list().first { $0.id == "processes" })
        #expect(panel.dock == .trailing)
        #expect(panel.title == L("ui-panel-processes"))
        #expect(panel.icon == .article)
        #expect(panel.summary == nil)
        #expect(panel.count == 0)
        let model = DockModel(page: "terminal", panels: list(), settings: fixture.model.settings, window: WindowState())
        #expect(model.panels(in: .trailing).map(\.id) == ["monitor", "processes", "system", "commands", "sample-2"])
        #expect(model.active(in: .trailing)?.id == "monitor")
    }

    @Test func aSavedLayoutKeepsWhereTheProcessesPanelWas() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let (settings, window) = (fixture.model.settings, WindowState())
        let model = { (panels: [Panel]) in DockModel(page: "terminal", panels: panels, settings: settings, window: window) }
        let all = panels(stores, .terminal)
        let before = all.filter { $0.id != "processes" }
        await model(before).select("monitor")
        #expect(
            settings.layout(page: "terminal")?.trailing == DockState(panels: ["monitor", "system", "commands"], active: "monitor", size: nil, collapsed: false)
        )
        #expect(model(all).panels(in: .trailing).map(\.id) == ["monitor", "system", "commands", "processes"])
        #expect(model(all).active(in: .trailing)?.id == "monitor")

        await model(all).move("processes", to: .bottom)
        #expect(model(all).panels(in: .bottom).map(\.id).last == "processes")
        let reopened = model(panels(stores, .terminal))
        #expect(reopened.panels(in: .bottom).map(\.id) == ["files", "transfers", "forwards", "command-history", "processes"])
        #expect(reopened.panels(in: .trailing).map(\.id) == ["monitor", "system", "commands"])
        #expect(reopened.active(in: .trailing)?.id == "monitor")
        #expect(window.layoutStatus.error == nil)
    }

    @Test func theTerminalPageOffersTheFilesPanel() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { panels(stores, .terminal, samples: samples) }
        let panel = try #require(list().first { $0.id == "files" })
        #expect(panel.dock == .bottom)
        #expect(panel.title == L("ui-panel-files"))
        #expect(panel.icon == .folder)
        #expect(panel.summary == nil)
        #expect(panel.accessory != nil)
        #expect(list().filter { $0.accessory != nil }.map(\.id) == ["files"])
        let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await fixture.waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected && stores.files.session == session
        }
        #expect(list().first { $0.id == "files" }?.summary == nil)
        #expect(await stores.files.open(session: session).message == nil)
        try await fixture.waitUntil { stores.files.snapshot.status == .ready }
        #expect(list().first { $0.id == "files" }?.summary == "/home/mock")
    }

    @Test func theTerminalPageOffersTheTransfersPanel() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let panel = try #require(panels(stores, .terminal).first { $0.id == "transfers" })
        #expect(panel.dock == .bottom)
        #expect(panel.title == L("ui-nav-transfers"))
        #expect(panel.icon == .arrowsDownUp)
    }

    @Test func theTransfersSummaryCountsRunningRows() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let transfers = stores.transfers
        let panel = { panels(stores, .terminal).first { $0.id == "transfers" } }
        #expect(try #require(panel()).summary == nil)
        #expect(try #require(panel()).count == 0)

        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        let local = FileManager.default.temporaryDirectory.appending(path: "rokan-panels-tests").path
        #expect(await transfers.download(at: place, rows: rows, to: local).message == nil)
        try await fixture.waitUntil { fixture.app.mockTransfers() == 1 && transfers.snapshot.running == 1 }
        let running = try #require(panel())
        #expect(!transfers.snapshot.summary.isEmpty)
        #expect(running.summary == transfers.snapshot.summary)
        #expect(running.count == 1)
    }

    @Test func theTerminalPageOffersForwardsHistoryAndSystem() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = { panels(stores, .terminal) }
        let forwards = try #require(list().first { $0.id == "forwards" })
        #expect(forwards.dock == .bottom)
        #expect(forwards.title == L("ui-nav-forwards"))
        #expect(forwards.count == 0)
        #expect(forwards.summary == labelCount(id: "ui-forwards-running-count", n: 0))
        try await stores.forwards.start(Fixture.Showcase.forwards[0]).get()
        try await fixture.waitUntil { stores.forwards.snapshot.running == 1 }
        #expect(list().first { $0.id == "forwards" }?.count == 1)
        let history = try #require(list().first { $0.id == "command-history" })
        #expect(history.dock == .bottom)
        #expect(history.title == L("ui-command-history"))
        let system = try #require(list().first { $0.id == "system" })
        #expect(system.dock == .trailing)
        #expect(system.title == L("hosts-column-os"))
        #expect(system.summary == nil && system.count == 0)
        let model = DockModel(page: "terminal", panels: list(), settings: fixture.model.settings, window: WindowState())
        #expect(model.panels(in: .bottom).map(\.id) == ["files", "transfers", "forwards", "command-history"])
        #expect(model.panels(in: .trailing).map(\.id) == ["monitor", "processes", "system", "commands"])
    }

    @Test func settingsOffersNothing() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let list = panels(stores, .settings, samples: samples)
        #expect(list.isEmpty)
    }

    @Test func forwardsOffersTheFilterAndTheSelectedRowsDetail() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let forwards = stores.forwards
        let list = { panels(stores, .forwards, samples: samples) }
        #expect(list().map(\.id) == ["forwards-filter"])
        let filter = try #require(list().first)
        #expect(filter.dock == .leading)
        #expect(filter.title == L("ui-panel-filter"))
        #expect(filter.icon == .funnelSimple)
        #expect(filter.summary == labelCount(id: "ui-forwards-running-count", n: forwards.snapshot.running))

        let named = Fixture.Showcase.forwards[0]
        forwards.selection = named
        #expect(list().map(\.id) == ["forwards-filter", "forward-detail"])
        let detail = try #require(list().last)
        #expect(detail.dock == .trailing)
        #expect(detail.header)
        #expect(detail.title == L("ui-forwards-detail"))
        #expect(detail.icon == .info)
        #expect(detail.summary == "Grafana")
        #expect(detail.summary == forwards.snapshot.rows.first { $0.id == named }?.name)

        let unnamed = Fixture.Showcase.forwards[1]
        forwards.beginEdit(unnamed, origin: .page)
        var input = try #require(forwards.editing).input
        input.name = ""
        forwards.update(input)
        _ = try await forwards.saveEdit(#require(forwards.editing)).get()
        let row = try #require(forwards.snapshot.rows.first { $0.id == unnamed })
        #expect(row.name.isEmpty)
        forwards.selection = unnamed
        #expect(list().last?.summary == row.listen)
    }

    @Test func theTransfersPageOffersItsFilterAndTheSelectedRowsDetail() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let transfers = stores.transfers
        let list = { panels(stores, .transfers, samples: samples) }
        #expect(list().map(\.id) == ["transfers-filter"])
        let filter = try #require(list().first)
        #expect(filter.dock == .leading)
        #expect(filter.title == L("ui-panel-filter"))
        #expect(filter.summary == labelCount(id: "ui-transfers-running-count", n: transfers.snapshot.running))

        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        let local = FileManager.default.temporaryDirectory.appending(path: "rokan-panels-tests").path
        #expect(await transfers.download(at: place, rows: rows, to: local).message == nil)
        let row = try #require(transfers.pages(nil).first)
        transfers.selection = row.id
        #expect(list().map(\.id) == ["transfers-filter", "transfer-detail"])
        let detail = try #require(list().last)
        #expect(detail.dock == .trailing)
        #expect(detail.header)
        #expect(detail.title == L("ui-transfers-detail"))
        #expect(detail.summary == row.name)

        transfers.setFilter(TransferFilter(query: "", scope: .failed, direction: nil, connection: nil))
        #expect(transfers.pages(.page).isEmpty)
        #expect(list().map(\.id) == ["transfers-filter", "transfer-detail"])
    }

    @Test func detailKeepsItsDockWhileNoRowIsSelected() async throws {
        let (fixture, stores) = try await stores()
        defer { fixture.model.shutdown() }
        let window = WindowState()
        let settings = fixture.model.settings
        let model = {
            DockModel(
                page: "forwards",
                panels: panels(stores, .forwards),
                settings: settings, window: window
            )
        }
        let id = Fixture.Showcase.forwards[0]
        stores.forwards.selection = id
        await model().move("forward-detail", to: .bottom)
        #expect(model().panels(in: .bottom).map(\.id) == ["forward-detail"])
        stores.forwards.selection = nil
        #expect(model().catalogue.map(\.id) == ["forwards-filter"])
        await model().toggle(.leading)
        stores.forwards.selection = id
        let shown = model()
        #expect(shown.panels(in: .bottom).map(\.id) == ["forward-detail"])
        #expect(shown.panels(in: .trailing).isEmpty)
        #expect(shown.panels(in: .leading).map(\.id) == ["forwards-filter"])
        #expect(shown.collapsed(.leading, auto: []))
        #expect(window.layoutStatus.error == nil)
    }
}
