import Observation
import os
import RokanCore
@testable import RokanKit
import Testing

@MainActor struct StoreTests {
    @Test func rowCacheDropsOnRevision() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let hosts = stores.hosts
        try await fixture.waitUntil { hosts.snapshot.total == 3 }
        #expect(hosts.row(at: 0)?.name.hasPrefix("db-") == false)
        hosts.setQuery("db")
        #expect(hosts.row(at: 0)?.name.hasPrefix("db-") == true)
    }

    @Test func rowCacheDropsOnLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let (fixture, stores) = try await Fixture.stores(Fixture.populated)
            defer { fixture.model.shutdown() }
            let hosts = stores.hosts
            try await fixture.waitUntil { hosts.snapshot.total == 3 }
            let before = try #require(hosts.row(at: 0)?.lastUsed)
            let revision = hosts.snapshot.revision
            try await fixture.model.settings.setLanguage(.tag(tag: "zh-Hans"))
            try await fixture.waitUntil { Labels.shared.language == "zh-Hans" }
            let after = hosts.row(at: 0)?.lastUsed
            let rust = hosts.hosts.rows(offset: 0, limit: 1)
            try await fixture.model.settings.setLanguage(.tag(tag: "en"))
            try await fixture.waitUntil { Labels.shared.language == "en" }
            #expect(rust.revision == revision)
            #expect(after != before)
            #expect(after == rust.rows.first?.lastUsed)
        }
    }

    @Test func rowOutsideOrStaleIsNil() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let recorder = RecordingHosts(fixture.app.hosts())
        let hosts = HostsStore(hosts: recorder, sessions: stores.sessions, bridge: fixture.bridge, app: fixture.model)
        try await fixture.waitUntil { hosts.snapshot.total == Fixture.Showcase.total }
        #expect(hosts.row(at: -1) == nil)
        #expect(hosts.row(at: Int(hosts.snapshot.shown)) == nil)
        #expect(recorder.limits.isEmpty)
        recorder.shiftNextPage()
        #expect(hosts.row(at: 0) == nil)
        #expect(hosts.blocks.isEmpty)
        #expect(hosts.row(at: 0) != nil)
        #expect(recorder.limits.count == 2)
    }

    @Test func columnsObservable() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let columns = [ColumnState(id: "host", visible: true, userSet: true, width: 70)]
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = settings.tables } onChange: { changes.withLock { $0 += 1 } }
        try await settings.setColumns(table: "hosts", columns: columns).get()
        #expect(changes.withLock { $0 } == 1)
        #expect(settings.tables["hosts"]?.columns == columns)
        let fresh = SettingsStore(model: fixture.app.settings(), bridge: fixture.bridge)
        #expect(fresh.table("hosts")?.columns.first?.width == 70)
        #expect(fresh.tables["hosts"]?.columns == columns)
    }

    @Test func overlappingActionsKeepTheirResults() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let recorder = RecordingHosts(fixture.app.hosts())
        let hosts = HostsStore(hosts: recorder, sessions: stores.sessions, bridge: fixture.bridge, app: fixture.model)
        try await fixture.waitUntil { hosts.snapshot.total == Fixture.Showcase.total }
        recorder.holdCreate()
        let creating = Task { await hosts.createGroup(parent: nil, name: "Ops") }
        try await fixture.waitUntil { recorder.creates == 1 }
        let renamed = await hosts.renameGroup(id: "missing", name: "x")
        #expect(renamed.message != nil)
        recorder.open()
        let created = await creating.value
        #expect(created.message == nil)
        #expect(try hosts.snapshot.groups.contains { $0.id == (try created.get()) })
        #expect(renamed.message != nil)
    }

    @Test func layoutObservable() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let data = Self.collapsed
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = settings.layouts } onChange: { changes.withLock { $0 += 1 } }
        try await settings.editLayout(page: "overview", panels: [], edit: .replace(layout: data)).get()
        #expect(changes.withLock { $0 } == 1)
        #expect(settings.layouts["overview"] == data)
        let fresh = SettingsStore(model: fixture.app.settings(), bridge: fixture.bridge)
        #expect(fresh.layout(page: "overview") == data)
        #expect(fresh.layouts["overview"] == data)
        #expect(fresh.layout(page: "terminal") == nil)
    }

    @Test func layoutsChangedByTheCoreReplaceCachedRecords() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        try await settings.editLayout(page: "overview", panels: [], edit: .toggle(dock: .leading)).get()
        #expect(settings.layout(page: "terminal") == nil)
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking { _ = settings.layout(page: "terminal") } onChange: { changes.withLock { $0 += 1 } }
        let core = fixture.app.settings()
        for page in ["overview", "terminal"] {
            try await core.editLayout(page: page, panels: [], edit: .replace(layout: Self.collapsed)).wait()
        }
        try await fixture.waitUntil { ["overview", "terminal"].allSatisfy { settings.layout(page: $0) == Self.collapsed } }
        #expect(changes.withLock { $0 } == 1)
        try await core.resetLayouts().wait()
        try await fixture.waitUntil { settings.layouts.isEmpty }
    }

    @Test func failedEditsAndResetRefreshCachedRecords() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let defs = fixture.app.hosts().state().columns
        let first = try #require(defs.first)
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        let columns = await settings.editColumns(table: "hosts", defs: defs, edit: .visible(id: first.id, on: false))
        #expect(columns.message != nil && settings.tables["hosts"]?.columns.first?.visible == false)
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        let layout = await settings.editLayout(page: "overview", panels: [], edit: .toggle(dock: .leading))
        #expect(layout.message != nil && settings.layouts["overview"]?.leading.collapsed == true)
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        await #expect(throws: StoreError.self) { try await settings.resetLayouts() }
        #expect(settings.layouts.isEmpty && settings.layout(page: "overview") == nil)
    }

    private static var collapsed: PageLayout {
        var layout = settled(stored: nil, panels: [])
        layout.leading.collapsed = true
        return layout
    }
}
