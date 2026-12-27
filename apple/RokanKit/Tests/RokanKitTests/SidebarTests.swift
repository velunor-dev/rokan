// Sidebar model, navigation and layout tests. ShellScene is shared by other hosted panel tests.
// Wait for the measured dock layout because the initial zero-size pass makes every expanded dock give way.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct SidebarTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let window: WindowState
        let confirmer: AnsweringConfirmer

        var sidebar: SidebarModel {
            SidebarModel(
                model: fixture.model, hosts: stores.hosts, sessions: stores.sessions, editor: stores.editor,
                settings: fixture.model.settings, window: window, confirmer: confirmer
            )
        }
    }

    private func scene() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        return Scene(fixture: fixture, stores: stores, window: WindowState(), confirmer: AnsweringConfirmer(true))
    }

    private func visible(_ sidebar: SidebarModel) -> [String] {
        sidebar.groupLines(terminal: false).flatMap { line -> [String] in
            switch line {
            case .group(let group, _, _): ["sidebar-group-\(group.id)"]
            case .hosts(let group, let count, _):
                (0..<Int(count)).map { sidebar.hosts.groupHost(group, at: $0).map(SidebarModel.identifier(host:)) ?? "missing" }
            case .ungrouped: ["ungrouped"]
            }
        }
    }

    private func groupMembers(_ s: Scene, _ group: String?) -> [String] {
        s.stores.hosts.hosts.groupHosts(group: group, offset: 0, limit: 200).hosts.map { "sidebar-host-\($0.id)" }
    }

    @Test func scopeSetsHostsScope() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        s.sidebar.select(.favorites)
        #expect(s.stores.hosts.snapshot.scope == .favorites)
        #expect(s.fixture.model.page == .overview)
        #expect(s.sidebar.isSelected(.favorites))
        #expect(!s.sidebar.isSelected(.all))
    }

    @Test func groupOnTerminalSwitchesToOverview() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        s.fixture.model.page = .terminal
        s.sidebar.select(.group(id: Fixture.Showcase.databases))
        #expect(s.fixture.model.page == .overview)
        #expect(s.stores.hosts.snapshot.scope == .group(id: Fixture.Showcase.databases))
    }

    @Test func filterSetsQuery() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        s.sidebar.filter("db")
        #expect(s.stores.hosts.snapshot.query == "db")
    }

    @Test func expandShowsHosts() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let production = Fixture.Showcase.production
        let databases = Fixture.Showcase.databases
        #expect(visible(sidebar) == ["sidebar-group-\(production)", "sidebar-group-\(Fixture.Showcase.staging)"])
        sidebar.setExpanded(true, group: production)
        sidebar.setExpanded(true, group: databases)
        let ids = visible(sidebar)
        let members = groupMembers(s, databases)
        #expect(!members.isEmpty)
        let start = try #require(ids.firstIndex(of: "sidebar-group-\(databases)"))
        #expect(Array(ids[(start + 1)...].prefix(members.count)) == members)
        let direct = groupMembers(s, production)
        #expect(Array(ids[(start + 1 + members.count)...].prefix(direct.count)) == direct)
        sidebar.setExpanded(false, group: production)
        let collapsed = visible(sidebar)
        #expect(!collapsed.contains("sidebar-group-\(databases)"))
        #expect(!collapsed.contains { $0.hasPrefix("sidebar-host-") })
    }

    @Test func largeGroupFetchesByBlock() async throws {
        let (fixture, stores) = try await Fixture.stores(.populated(connections: 5000, groups: 1))
        defer { fixture.model.shutdown() }
        let recorder = RecordingHosts(fixture.app.hosts())
        let hosts = HostsStore(hosts: recorder, sessions: stores.sessions, bridge: fixture.bridge, app: fixture.model)
        try await fixture.waitUntil { hosts.snapshot.total == 5000 }
        let sidebar = SidebarModel(
            model: fixture.model, hosts: hosts, sessions: stores.sessions, editor: stores.editor,
            settings: fixture.model.settings, window: WindowState(), confirmer: AnsweringConfirmer(true)
        )
        let group = try #require(hosts.snapshot.groups.first)
        #expect(group.members == 5000)
        sidebar.setExpanded(true, group: group.id)
        #expect(sidebar.groupLines(terminal: false).last == .hosts(group: group.id, count: 5000, depth: 1))
        #expect(recorder.groupPages.isEmpty)
        let expected = fixture.app.hosts().groupHosts(group: group.id, offset: 250, limit: 1).hosts.first
        #expect(hosts.groupHost(group.id, at: 250) == expected)
        #expect(hosts.groupHost(group.id, at: 399) != nil)
        #expect(recorder.groupPages == [[200, 200]])
        hosts.setQuery("1")
        #expect(hosts.groupHost(group.id, at: 250) == expected)
        #expect(recorder.groupPages == [[200, 200], [200, 200]])
        recorder.shiftNextPage()
        #expect(hosts.groupHost(group.id, at: 0) == nil)
        #expect(hosts.groupHost(group.id, at: 0) != nil)
        #expect(recorder.groupPages.count == 4)
    }

    @Test func hostClickOpens() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        sidebar.setExpanded(true, group: Fixture.Showcase.production)
        let host = try #require(sidebar.groupLines(terminal: false).flatMap { line -> [GroupHost] in
            guard case .hosts(let group, let count, _) = line else { return [] }
            return (0..<Int(count)).compactMap { s.stores.hosts.groupHost(group, at: $0) }
        }.first { !s.stores.hosts.hosts.requiresEdit(id: $0.id) })
        await sidebar.open(host: host.id)
        #expect(s.stores.sessions.snapshot.sessions.count == 1)
        #expect(s.fixture.model.page == .terminal)
        #expect(s.window.sheet == nil)
        await sidebar.open(host: Fixture.Showcase.hosts[2])
        #expect(s.window.sheet == .editor)
        #expect(s.stores.editor.snapshot.id == Fixture.Showcase.hosts[2])
        #expect(s.stores.sessions.snapshot.sessions.count == 1)
    }

    @Test func theTerminalPageListsHostsAndForwardsWhileTheOverviewKeepsItsSections() {
        #expect(SidebarModel.sections(page: .overview) == [.scopes, .groups, .sessions, .forwards, .tags])
        #expect(SidebarModel.sections(page: .terminal) == [.hosts, .forwards])
    }

    @Test func aHeadingFoldsItsGroupOnTheTerminalPageOnly() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let headings = {
            sidebar.lines(page: .terminal, forwards: [], naming: GroupNaming()).compactMap { line -> String? in
                guard case .heading(_, let name, let depth, let expanded) = line else { return nil }
                return "\(name) \(depth) \(expanded)"
            }
        }
        let ungrouped = L("hosts-ungrouped")
        #expect(headings() == ["Production 0 true", "Databases 1 true", "Staging 0 true", "\(ungrouped) 0 true"])
        sidebar.toggleHeading(Fixture.Showcase.production)
        sidebar.toggleHeading(nil)
        #expect(headings() == ["Production 0 false", "Staging 0 true", "\(ungrouped) 0 false"])
        #expect(s.window.expandedGroups.isEmpty)
        sidebar.toggleHeading(Fixture.Showcase.production)
        #expect(headings().contains("Databases 1 true"))
    }

    @Test func aHostRowColorsTheReadingItShows() {
        var reading = usage("a")
        reading.sidebarText = "CPU 23%"
        let shown = { (selected: Bool) in SidebarModel.usage(reading, selected: selected).map { ($0.text, $0.color) } }
        #expect(shown(false)! == ("CPU 23%", .textTertiary))
        #expect(shown(true)! == ("CPU 23%", .textSecondary))
        reading.sidebarTone = .high
        #expect(shown(true)! == ("CPU 23%", .statusWarn))
        reading.sidebarTone = .alert
        #expect(shown(true)! == ("CPU 23%", .textAlert))
        #expect(SidebarModel.usage(usage("a"), selected: false) == nil)
    }

    @Test func aHostRowSpeaksItsStatusCpuAndDiskAlert() {
        var reading = usage("a", cpu: 230, cpuText: "23%")
        let connected = labelCount(id: "ui-host-status-sessions", n: 2)
        let host = GroupHost(id: "a", name: "web", status: .connected(sessions: 2), statusText: connected)
        let cpu = L("ui-sidebar-cpu", ["percent": "23%"])
        #expect(SidebarModel.spoken(host, usage: reading) == "\(connected), \(cpu)")
        reading.cpuLevel = .alert
        reading.diskText = "86%"
        reading.diskLevel = .alert
        let disk = L("ui-sidebar-disk", ["percent": "86%"])
        let alert = L("ui-monitor-alert")
        #expect(SidebarModel.spoken(host, usage: reading) == "\(connected), \(cpu), \(alert), \(disk), \(alert)")
        reading.diskText = ""
        #expect(SidebarModel.spoken(host, usage: reading) == "\(connected), \(cpu), \(alert)")
    }

    @Test func aHostClickOnTheTerminalPageFocusesItsSessionAndTheFocusedHostIsSelected() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let (first, second) = (Fixture.Showcase.hosts[0], Fixture.Showcase.hosts[1])
        let session = s.stores.sessions.connect(connection: first)
        s.stores.sessions.openLocal()
        try await s.fixture.waitUntil { s.stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected }
        #expect(!sidebar.isFocused(host: first))
        await sidebar.select(host: first)
        #expect(s.stores.sessions.focusedSession?.id == session)
        #expect(s.fixture.model.page == .terminal)
        #expect(sidebar.isFocused(host: first))
        #expect(!sidebar.isFocused(host: second))
        await sidebar.select(host: second)
        #expect(s.stores.sessions.snapshot.sessions.count == 3)
        #expect(sidebar.isFocused(host: second))
    }

    @Test func newConnectionOpensTheEditorForANewHost() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        s.fixture.model.page = .terminal
        await s.sidebar.newConnection()
        #expect(s.window.sheet == .editor)
        #expect(s.stores.editor.snapshot.id == nil)
        #expect(s.window.sidebarStatus.error == nil)
    }

    @Test func activeSessions() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let first = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        let second = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        #expect(sidebar.sessionList.map(SidebarModel.identifier(session:)) == ["sidebar-session-\(first)", "sidebar-session-\(second)"])
        #expect(s.stores.sessions.activeTab?.focused == second)
        sidebar.focus(session: first)
        #expect(s.stores.sessions.activeTab?.focused == first)
        #expect(s.fixture.model.page == .terminal)
    }

    @Test func theForwardsSectionListsTheRunningOnesWhateverThePageFilter() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        try await s.fixture.waitUntil { !s.stores.forwards.snapshot.loading }
        let forwards = s.stores.forwards
        #expect(forwards.snapshot.runningRows.isEmpty)
        let grafana = Fixture.Showcase.forwards[0]
        #expect(await forwards.start(grafana).message == nil)
        forwards.setFilter(ForwardFilter(query: "", scope: .stopped, kind: nil, connection: nil))
        try await s.fixture.waitUntil { forwards.snapshot.runningRows.map(\.id) == [grafana] }
        #expect(!forwards.snapshot.rows.contains { $0.id == grafana })
        let row = try #require(forwards.snapshot.runningRows.first)
        #expect(ForwardDetailModel.dot(row.state) == .filled(.statusOk))
    }

    @Test func collapsePerPage() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        #expect(s.field("sidebar-filter") != nil)
        let dock = DockModel(page: "overview", panels: s.panels(.overview), settings: s.settings, window: s.window)
        await dock.toggle(.leading)
        #expect(s.settings.layouts["overview"]?.leading.collapsed == true)
        #expect(s.settings.layouts["terminal"] == nil)
        try await s.until { s.field("sidebar-filter") == nil }
        #expect(s.window.dockAuto["overview"] == [])

        s.fixture.model.page = .terminal
        try await s.until { s.window.dockAuto["terminal"] == [] && s.field("sidebar-filter") != nil }
        #expect(s.settings.layouts["terminal"] == nil)

        s.fixture.model.page = .overview
        await dock.toggle(.leading)
        try await s.until { s.field("sidebar-filter") != nil }
        let fresh = SettingsStore(model: s.fixture.app.settings(), bridge: s.fixture.bridge)
        #expect(fresh.layout(page: "overview")?.leading.collapsed == false)
        #expect(fresh.layout(page: "overview")?.leading.panels == ["hosts"])
    }

    @Test func theHostsSidebarKeepsItsViewAcrossOverviewAndTerminal() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let filter = try #require(s.field("sidebar-filter"))
        s.fixture.model.page = .terminal
        try await s.until { s.window.dockAuto["terminal"] == [] && s.field("sidebar-filter") != nil }
        #expect(s.field("sidebar-filter") === filter)
        s.fixture.model.page = .overview
        try await s.until { s.window.dockAuto["overview"] == [] && s.field("sidebar-filter") != nil }
        #expect(s.field("sidebar-filter") === filter)
    }

    @Test func aFailedToggleReportsOnlyToLayoutStatus() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let settings = s.fixture.model.settings
        s.window.liveDocks["overview"] = [.leading]
        s.fixture.app.shutdown()
        await s.window.toggleDock(.leading, page: .overview, settings: settings)
        #expect(s.window.layoutStatus.error?.isEmpty == false)
        #expect(s.window.sidebarStatus.error == nil)
    }

    @Test func layoutTogglesFollowTheLiveDocks() async throws {
        let s = try await ShellScene.make(samples: ShellScene.samples)
        defer { s.close() }
        #expect(s.window.liveDocks["overview"] == [.leading, .bottom])
        s.fixture.model.page = .terminal
        try await s.until { s.window.liveDocks["terminal"] == [.leading, .bottom, .trailing] && s.window.dockAuto["terminal"] == [] }
        await s.window.toggleDock(.bottom, page: .terminal, settings: s.settings)
        #expect(s.settings.layouts["terminal"]?.bottom.collapsed == true)
        await s.window.toggleDock(.bottom, page: .terminal, settings: s.settings)
        #expect(s.settings.layouts["terminal"]?.bottom.collapsed == false)
        await s.window.toggleDock(.trailing, page: .overview, settings: s.settings)
        #expect(s.settings.layouts["overview"] == nil)
    }

    @Test func groupCreateRenameDelete() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let hosts = s.stores.hosts
        #expect(await sidebar.createGroup(name: "1") == nil)
        let group = try #require(hosts.snapshot.groups.first { $0.name == "1" })
        #expect(visible(sidebar).contains("sidebar-group-\(group.id)"))
        #expect(await sidebar.renameGroup(id: group.id, name: "2") == nil)
        let renamed = try #require(hosts.snapshot.groups.first { $0.id == group.id })
        #expect(renamed.name == "2")
        s.confirmer.answer = false
        #expect(await sidebar.deleteGroup(renamed) == nil)
        #expect(hosts.snapshot.groups.contains { $0.id == group.id })
        #expect(s.confirmer.asked.last?.title == L("ui-group-delete-confirm"))
        #expect(s.confirmer.asked.last?.action == L("ui-delete"))
        s.confirmer.answer = true
        #expect(await sidebar.deleteGroup(renamed) == nil)
        #expect(!hosts.snapshot.groups.contains { $0.id == group.id })
        #expect(s.confirmer.asked.count == 2)
        #expect(await sidebar.renameGroup(id: group.id, name: "3") != nil)
    }

    @Test func nameSaveBoundToItsField() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let recorder = RecordingHosts(s.fixture.app.hosts())
        let hosts = HostsStore(hosts: recorder, sessions: s.stores.sessions, bridge: s.fixture.bridge, app: s.fixture.model)
        let sidebar = SidebarModel(
            model: s.fixture.model, hosts: hosts, sessions: s.stores.sessions, editor: s.stores.editor,
            settings: s.fixture.model.settings, window: s.window, confirmer: s.confirmer
        )
        let naming = GroupNaming()
        naming.start(.new, draft: "")
        naming.edit("1")
        recorder.holdCreate()
        let first = Task { await naming.submit(sidebar) }
        try await s.fixture.waitUntil { recorder.creates == 1 }
        await naming.submit(sidebar)
        #expect(recorder.creates == 1)
        naming.cancel()
        naming.start(.new, draft: "")
        recorder.open()
        await first.value
        #expect(naming.kind == .new)
        #expect(naming.draft == "")
        #expect(naming.error == nil)
        #expect(hosts.snapshot.groups.filter { $0.name == "1" }.count == 1)
        naming.edit("2")
        await naming.submit(sidebar)
        #expect(naming.kind == nil)
        #expect(recorder.creates == 2)
    }

    @Test func nameFieldLockedWhileSaving() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let recorder = RecordingHosts(s.fixture.app.hosts())
        let hosts = HostsStore(hosts: recorder, sessions: s.stores.sessions, bridge: s.fixture.bridge, app: s.fixture.model)
        let sidebar = SidebarModel(
            model: s.fixture.model, hosts: hosts, sessions: s.stores.sessions, editor: s.stores.editor,
            settings: s.fixture.model.settings, window: s.window, confirmer: s.confirmer
        )
        let naming = GroupNaming()
        naming.start(.new, draft: "")
        naming.edit("1")
        #expect(!naming.locked)
        recorder.holdCreate()
        let saving = Task { await naming.submit(sidebar) }
        try await s.fixture.waitUntil { recorder.creates == 1 }
        #expect(naming.locked)
        naming.edit("12")
        #expect(naming.draft == "1")
        recorder.open()
        await saving.value
        #expect(naming.kind == nil)
        #expect(!naming.locked)
        #expect(hosts.snapshot.groups.contains { $0.name == "1" })
        #expect(!hosts.snapshot.groups.contains { $0.name == "12" })
    }

    @Test func openFailureShows() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        s.fixture.app.shutdown()
        await sidebar.open(host: Fixture.Showcase.hosts[0])
        #expect(s.window.sidebarStatus.error == L("error-unavailable"))
        #expect(s.fixture.model.page == .overview)
    }

    @Test func keyboardTree() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let sidebar = s.sidebar
        let naming = GroupNaming()
        let production = Fixture.Showcase.production
        let node = try #require(s.stores.hosts.snapshot.groups.first { $0.id == production })
        s.fixture.model.page = .terminal
        #expect(sidebar.key(.rightArrow, group: node, naming: naming))
        #expect(s.window.expandedGroups == [production])
        #expect(sidebar.key(.leftArrow, group: node, naming: naming))
        #expect(s.window.expandedGroups.isEmpty)
        #expect(sidebar.key(.space, group: node, naming: naming))
        #expect(s.window.expandedGroups == [production])
        #expect(sidebar.key(.space, group: node, naming: naming))
        #expect(s.window.expandedGroups.isEmpty)
        #expect(!sidebar.key(.downArrow, group: node, naming: naming))
        #expect(s.fixture.model.page == .terminal)
        #expect(sidebar.key(.return, group: node, naming: naming))
        #expect(s.stores.hosts.snapshot.scope == .group(id: production))
        #expect(s.fixture.model.page == .overview)
        #expect(naming.kind == nil)

        #expect(sidebar.key(.return, group: node, naming: naming))
        #expect(naming.kind == .rename(production))
        #expect(naming.draft == node.name)
        naming.edit("1")
        await naming.submit(sidebar)
        #expect(naming.kind == nil)
        #expect(s.stores.hosts.snapshot.groups.first { $0.id == production }?.name == "1")

        #expect(await sidebar.createGroup(name: "2") == nil)
        let spare = try #require(s.stores.hosts.snapshot.groups.first { $0.name == "2" })
        #expect(sidebar.key(.delete, group: spare, naming: naming))
        try await s.fixture.waitUntil { !s.stores.hosts.snapshot.groups.contains { $0.id == spare.id } }
        #expect(s.confirmer.asked.last?.identifier == "group-delete")
    }
}

@MainActor struct ShellScene: HostedScene {
    static let samples = [("sample-1", Dock.bottom), ("sample-2", Dock.trailing)].map { id, dock in
        Panel(id: id, title: id, icon: .selection, dock: dock) { AnyView(EmptyView()) }
    }

    let fixture: Fixture
    let stores: Stores
    let window: WindowState
    let hosting: NSHostingView<AnyView>
    let frame: NSWindow

    static func make(samples: [Panel] = [], page: AppPage = .overview, scenario: MockScenario = .showcase, updates: (any UpdateChecking)? = nil) async throws -> ShellScene {
        let (fixture, stores) = try await Fixture.stores(scenario)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total && !stores.forwards.snapshot.loading }
        let model = fixture.model
        model.page = page
        let window = WindowState()
        let shell = Shell(model: model, registry: ShortcutRegistry(), sessions: stores.sessions, samples: samples)
            .environment(model.settings).environment(window).environment(model).environment(stores.sessions).environment(stores.prompts)
            .environment(stores.hosts).environment(stores.editor).environment(stores.importer).environment(stores.keys)
            .environment(stores.forwards).environment(stores.commands).environment(stores.files).environment(stores.documents).environment(stores.transfers)
            .environment(stores.ai).environment(stores.containers).environment(stores.monitor).environment(stores.processes).environment(stores.activity).environment(stores.costs).environment(stores.plugins)
            .environment(\.updates, updates).environment(\._accessibilityReduceMotion, false)
        let hosting = NSHostingView(rootView: AnyView(shell))
        hosting.sizingOptions = []
        let frame = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1440, height: 700), styleMask: [.titled], backing: .buffered, defer: false
        )
        frame.isReleasedWhenClosed = false
        let container = NSView()
        frame.contentView = container
        hosting.autoresizingMask = [.width, .height]
        hosting.frame = container.bounds
        container.addSubview(hosting)
        let scene = ShellScene(fixture: fixture, stores: stores, window: window, hosting: hosting, frame: frame)
        let key = try #require(WindowState.layoutPage(page))
        try await scene.until { window.dockAuto[key] == [] }
        return scene
    }

    var settings: SettingsStore { fixture.model.settings }

    func panels(_ page: AppPage) -> [Panel] {
        Panels.list(
            page: page, activity: stores.activity, hosts: stores.hosts, forwards: stores.forwards, transfers: stores.transfers,
            commands: stores.commands, files: stores.files, samples: [], costs: stores.costs, plugins: stores.plugins
        )
    }

    func field(_ identifier: String) -> NSTextField? {
        var stack: [NSView] = [hosting]
        while let view = stack.popLast() {
            if let field = view as? NSTextField, field.accessibilityIdentifier() == identifier { return field }
            stack += view.subviews
        }
        return nil
    }

    func resize(_ width: CGFloat) {
        frame.setContentSize(NSSize(width: width, height: 700))
    }

    func close() { fixture.close(frame) }
}
