// Tests forward filters and layout priorities in narrow windows. Use whole-point widths because the
// window rounds its content size.
import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private struct Scene {
    struct Steps: Equatable {
        var columns = false
        var auto: Set<Dock> = []
    }

    let fixture: Fixture
    let stores: Stores
    let window: WindowState
    let confirmer = AnsweringConfirmer(true)
    var shell: ShellScene?

    static func make() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { !stores.forwards.snapshot.loading }
        return Scene(fixture: fixture, stores: stores, window: WindowState())
    }

    static func hosted() async throws -> Scene {
        let shell = try await ShellScene.make(page: .forwards)
        let scene = Scene(fixture: shell.fixture, stores: shell.stores, window: shell.window, shell: shell)
        try await scene.until { scene.table != nil }
        return scene
    }

    var forwards: ForwardsStore { stores.forwards }
    var settings: SettingsStore { fixture.model.settings }
    var metrics: Metrics { settings.theme.metrics }

    var sidebar: ForwardsSidebarModel { ForwardsSidebarModel(forwards: forwards) }

    var page: ForwardsPageModel { ForwardsPageModel(forwards: forwards, window: window, confirmer: confirmer) }

    var columns: [LayoutColumn] {
        ColumnRecord(table: "forwards", defs: forwards.snapshot.columns, settings: settings, status: window.forwardsStatus).columns()
    }

    var toolbarWidth: CGFloat {
        NSHostingView(rootView: ForwardsToolbar(model: page, measured: { _ in }).environment(settings))
            .fittingSize.width
    }

    func until(_ condition: @MainActor () -> Bool) async throws {
        try await fixture.waitUntil(laying: shell?.hosting, condition)
    }

    func run(_ id: String) async throws {
        var started = false
        let task = Task {
            #expect(await forwards.start(id).message == nil)
            started = true
        }
        defer { task.cancel() }
        try #require(await eventually { started }, "Timed out starting the reference forward")
        try await until { forwards.snapshot.rows.first { $0.id == id }?.state == .running }
    }

    var retained: CGFloat {
        let scale = CGFloat(metrics.scale)
        let kept = Set(TableLayout.shown(columns, available: 0, scale: scale))
        return columns.filter { kept.contains($0.id) }.reduce(0) { $0 + $1.points(scale) }
    }

    var allColumns: CGFloat {
        let scale = CGFloat(metrics.scale)
        return columns.filter(\.visible).reduce(0) { $0 + $1.points(scale) }
    }

    func need() async throws -> CGFloat {
        let need = max(retained, toolbarWidth)
        try await until { abs((window.centerMin["forwards"] ?? 0) - need) < 4 }
        let reported = try #require(window.centerMin["forwards"])
        return reported
    }

    func thresholds(need: CGFloat, leading: Float? = nil) -> (detail: CGFloat, sidebar: CGFloat) {
        let side = CGFloat(leading ?? metrics.sidebarWidth)
        let centre = max(need, CGFloat(metrics.centerMinWidth))
        return (side + centre + CGFloat(metrics.detailWidth), side + centre)
    }

    func pin(_ ids: [String], widths: [String: UInt32] = [:]) async throws {
        let pinned = columns.map {
            ColumnState(id: $0.id, visible: $0.visible, userSet: ids.contains($0.id), width: widths[$0.id] ?? $0.width)
        }
        try await settings.setColumns(table: "forwards", columns: pinned).get()
    }

    var table: NSScrollView? {
        shell.flatMap { $0.hosting.testDescendants.lazy.compactMap { $0 as? ForwardTableView }.first }?.enclosingScrollView
    }

    var shownColumns: [String] {
        (table?.documentView as? NSTableView)?.tableColumns.filter { !$0.isHidden }.map(\.identifier.rawValue) ?? []
    }

    var steps: Steps {
        Steps(
            columns: shownColumns.count < columns.filter(\.visible).count, auto: window.dockAuto["forwards"] ?? []
        )
    }

    func resize(_ width: CGFloat) { shell?.resize(width) }

    func close() {
        if let shell { shell.close() } else { fixture.model.shutdown() }
    }
}

@MainActor @Suite(.serialized) struct ForwardsSidebarTests {
    private let ids = Fixture.Showcase.forwards

    @Test func sidebarCountsAndFiltersFollowKindScopeAndHost() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let snapshot = s.forwards.snapshot
        let sidebar = s.sidebar
        #expect(sidebar.all.selected && sidebar.all.count == Int(snapshot.total))
        sidebar.search("missing-xyz")
        #expect(s.forwards.snapshot.rows.isEmpty && s.forwards.snapshot.allRows.count == ids.count)
        sidebar.search("")
        #expect(sidebar.kinds.map(\.id) == ["forwards-kind-local", "forwards-kind-remote", "forwards-kind-dynamic"])
        #expect(sidebar.hosts.map(\.id) == snapshot.hosts.map { "forwards-host-\($0.connection)" })
        let connection = try #require(s.forwards.snapshot.rows.first { $0.id == ids[0] }).connection
        let item = { s.sidebar.hosts.first { $0.id == "forwards-host-\(connection)" } }
        #expect(try #require(item()).running == false)
        try await s.run(ids[0])
        #expect(s.sidebar.hosts.filter { $0.running == true }.map(\.id) == ["forwards-host-\(connection)"])
        s.page.choose(.running)
        #expect(s.forwards.snapshot.filter.scope == .running && s.forwards.snapshot.rows.map(\.id) == [ids[0]])
        s.page.choose(.stopped)
        #expect(s.forwards.snapshot.rows.count == ids.count - 1)
        #expect(!s.forwards.snapshot.rows.contains { $0.id == ids[0] })
        s.page.choose(.all)
        await s.forwards.stop(ids[0])
        try await s.until { item()?.running == false }
        s.sidebar.pick(kind: .remote)
        #expect(s.forwards.snapshot.rows.allSatisfy { $0.kind == .remote })
        #expect(s.sidebar.kinds.filter(\.selected).map(\.id) == ["forwards-kind-remote"])
        let chip = try #require(s.page.chips.first { $0.scope == .running })
        s.page.choose(chip.scope)
        #expect(s.forwards.snapshot.filter.scope == .running && s.forwards.snapshot.filter.kind == .remote)
        s.page.choose(.failed)
        #expect(s.page.chips.filter(\.selected).map(\.scope) == [.failed] && s.forwards.snapshot.filter.kind == .remote)
        s.page.clearFilter()
        #expect(s.sidebar.all.selected)
        s.sidebar.pick(kind: .local)
        #expect(s.forwards.snapshot.filter.kind == .local)
        s.sidebar.pick(kind: .local)
        #expect(s.forwards.snapshot.rows.count == ids.count)
        #expect(!s.sidebar.kinds.contains { $0.selected })

        let host = try #require(s.forwards.snapshot.hosts.first { $0.count > 1 })
        s.sidebar.pick(host: host.connection)
        #expect(s.forwards.snapshot.filter.connection == host.connection, "Host filter after clearing the kind")
        #expect(s.forwards.snapshot.rows.count == Int(host.count))
        #expect(s.forwards.snapshot.rows.allSatisfy { $0.connection == host.connection })
        #expect(s.sidebar.hosts.filter(\.selected).map(\.id) == ["forwards-host-\(host.connection)"])
        #expect(s.sidebar.hosts.count == s.forwards.snapshot.hosts.count)
        s.sidebar.pick(host: host.connection)
        #expect(s.forwards.snapshot.filter.connection == nil && s.forwards.snapshot.rows.count == ids.count)
    }

    @Test func narrowWindowOrder() async throws {
        let s = try await Scene.hosted()
        defer { s.close() }
        let need = try await s.need()
        let t = s.thresholds(need: need)
        let width = ((t.detail + t.sidebar) / 2).rounded()
        s.resize(width)
        s.forwards.selection = ids[0]
        try await s.until { s.window.liveDocks["forwards"] == [.leading, .trailing] && s.steps.auto == [.trailing] }
        let stages: [(width: CGFloat, steps: Scene.Steps)] = [
            (t.detail, .init()),
            (t.detail - 1, .init(auto: [.trailing])),
            (t.sidebar, .init(auto: [.trailing])),
            (t.sidebar - 1, .init(auto: [.trailing, .leading])),
            (s.allColumns, .init(auto: [.trailing, .leading])),
            (s.allColumns - 1, .init(columns: true, auto: [.trailing, .leading])),
        ]
        for stage in stages + stages.reversed().dropFirst() {
            s.resize(stage.width)
            try await s.until { s.steps == stage.steps }
            #expect(s.forwards.selection == ids[0] && s.page.detailRow?.id == ids[0])
            #expect(s.settings.layouts["forwards"] == nil)
        }
    }

    @Test func userCollapsedSidebarLeavesTheDetailMoreRoom() async throws {
        let s = try await Scene.hosted()
        defer { s.close() }
        s.forwards.selection = ids[0]
        let need = try await s.need()
        let model = s.fixture.model
        await s.window.toggleDock(.leading, page: model.page, settings: s.settings)
        #expect(s.settings.layouts["forwards"]?.leading.collapsed == true && s.settings.layouts["overview"] == nil)
        let hidden = s.thresholds(need: need, leading: 0)
        let full = s.thresholds(need: need)
        try #require(full.detail - hidden.detail > 20)

        s.resize((hidden.detail + 4).rounded(.up))
        try await s.until { s.steps.auto == [] }
        #expect(s.page.detailRow?.id == ids[0])
        s.resize((hidden.detail - 4).rounded(.down))
        try await s.until { s.steps.auto == [.trailing] }
        s.resize((hidden.detail + 4).rounded(.up))
        try await s.until { s.steps.auto == [] }
        await s.window.toggleDock(.leading, page: model.page, settings: s.settings)
        #expect(s.settings.layouts["forwards"]?.leading.collapsed == false && s.window.layoutStatus.error == nil)
    }

    @Test func pinnedColumnsCompressSoTheActionsStayInView() async throws {
        let s = try await Scene.hosted()
        defer { s.close() }
        s.resize(1800)
        try await s.pin(s.columns.filter { $0.def.priority > 0 }.map(\.id), widths: ["name": 240])
        let stored = try #require(s.settings.table("forwards")?.columns)
        let scroll = try #require(s.table)
        let table = try #require(scroll.documentView as? ForwardTableView)
        let coordinator = try #require(table.delegate as? ForwardTable.Coordinator)
        let inView = {
            let actions = table.rect(ofColumn: table.column(withIdentifier: .init("actions")))
            let clip = scroll.contentView.bounds
            return !actions.isEmpty && actions.minX >= clip.minX && actions.maxX <= clip.maxX
        }
        try await s.until { s.shownColumns.count == 8 && inView() }

        s.resize(CGFloat(s.metrics.minWindowWidth))
        try await s.until { s.steps.auto == [.leading] && s.shownColumns.count == 8 && inView() }
        #expect(!scroll.hasHorizontalScroller)
        #expect(TableLayout.edit(table, columns: coordinator.fitted, scale: CGFloat(s.metrics.scale)) == nil)
        coordinator.headerChanged()
        #expect(s.settings.table("forwards")?.columns == stored)

        s.resize(1800)
        try await s.until { inView() }
        #expect(s.settings.table("forwards")?.columns == stored)
    }
}
