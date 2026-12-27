// Tests that an empty list offers to clear the filter only while a filter or a search is active.
// The models answer with empty lists, because the mock hosts always have services, sites, certificates and images.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private final class EmptyManage: ManageModel, @unchecked Sendable {
    override func serviceState() -> ServicePane {
        var pane = super.serviceState()
        pane.count = 0
        return pane
    }

    override func sitesPane(known: UInt64) -> SitesPane {
        var pane = super.sitesPane(known: known)
        pane.list?.sites = []
        pane.rows = []
        return pane
    }

    override func certsPane(known: UInt64) -> CertsPane {
        var pane = super.certsPane(known: known)
        pane.list?.certs = []
        pane.list?.unreadable = []
        pane.list?.pending = [PendingCert(cert: "a", domains: ["example.com"], deploy: .reload, validation: .http)]
        pane.rows = []
        pane.unreadable = []
        return pane
    }
}

private final class EmptyContainers: Containers, @unchecked Sendable {
    override func state() -> ContainersSnapshot {
        var state = super.state()
        state.resourceTable.count = 0
        state.resourceTable.blocks = []
        return state
    }
}

@MainActor @Suite(.serialized) struct EmptyResultsTests {
    @Test(arguments: [
        (ManageSection.services, "manage-services", "manage-filter-1"), (.sites, "manage-sites", "sites-manual"),
        (.certs, "manage-certs", "cert-attention")
    ])
    func managePagesOfferToClearOnlyAnActiveFilter(_ section: ManageSection, page: String, filter: String) async throws {
        let (fixture, stores) = try await Fixture.stores(.management)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        let store = ManageStore(EmptyManage(unsafeFromHandle: fixture.app.manage().uniffiCloneHandle()), installer: fixture.app.plugins(), bridge: fixture.bridge)
        stores.sessions.connect(connection: id)
        store.watch(id)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        store.section = section
        await store.refresh()
        host.window.setContentSize(NSSize(width: 1100, height: 700))
        host.present(NSHostingView(rootView: ManagePage().environment(store).environment(stores.hosts).environment(fixture.model)
            .environment(fixture.model.settings).environment(WindowState())))
        try await check(fixture, host, page: page, filter: filter)
    }

    @Test(arguments: [RokanCore.Tab.images, .volumes, .networks])
    func containerTablesOfferToClearOnlyAnActiveFilter(_ tab: RokanCore.Tab) async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        let host = TestStatusHost()
        defer { host.close(); fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        try #require(fixture.app.mockContainers(connection: id, status: .ready))
        let store = ContainersStore(containers: EmptyContainers(unsafeFromHandle: fixture.app.containers().uniffiCloneHandle()), bridge: fixture.bridge)
        store.watch(id)
        try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .ready }
        store.changeTab(tab)
        try await fixture.waitUntil { store.snapshot.tab == tab && !store.snapshot.loadingResources }
        host.window.setContentSize(NSSize(width: 1100, height: 700))
        host.present(NSHostingView(rootView: ContainerTable(hidden: .constant([])).environment(store).environment(stores.sessions).environment(fixture.model)
            .environment(fixture.model.settings).environment(WindowState())))
        try await check(fixture, host, page: "containers", filter: tab == .images ? "container-filter-1" : nil)
    }

    private func check(_ fixture: Fixture, _ host: TestStatusHost, page: String, filter: String?) async throws {
        let clear = "\(page)-clear-filter"
        try await fixture.waitUntil { host.element("\(page)-empty") != nil }
        #expect(host.element(clear) == nil)
        guard let filter else { return }
        AX.press(try #require(host.element(filter)))
        try await fixture.waitUntil { host.element(clear) != nil }
        #expect(host.element("\(page)-empty") == nil)
        #expect(host.texts.contains(L("ui-filter-note")) == (page != "containers"))
        AX.press(try #require(host.element(clear)))
        try await fixture.waitUntil { host.element("\(page)-empty") != nil && host.element(clear) == nil }
    }
}
