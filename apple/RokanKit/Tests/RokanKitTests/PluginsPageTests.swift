// Tests that the plugins page and its dialogs draw what the core reports and send every choice back. The core judges the
// hosts, counts down and words all of it, so expectations come from its snapshots. The hosts are those of
// MockPluginsScene: prod-web-01 and prod-web-02 have no plugins, prod-db-01 and test-api-01 have PostgreSQL and Redis.
import AppKit
import Carbon.HIToolbox
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing
import UniformTypeIdentifiers

private final class RecordedPlugins: Plugins, @unchecked Sendable {
    let ports = OSAllocatedUnfairLock<[UInt32]?>(initialState: nil)

    override func answer(ticket: UInt64, accept: Bool, ports: [UInt32]) {
        self.ports.withLock { $0 = ports }
        super.answer(ticket: ticket, accept: accept, ports: ports)
    }
}

private extension StoreScene {
    static func plugins(_ scene: MockPluginsScene = .home, width: CGFloat = 1000, showing: Bool = true) async throws -> StoreScene {
        let made = try await make(.overview)
        try #require(await made.fixture.app.mockPluginsPage(scene: scene))
        try #require(await made.fixture.app.mockOverview())
        made.store.update { $0.open() }
        try await made.until { made.stores.hosts.commandTargets().filter(\.connected).count >= 4 && made.store.snapshot.rows.count >= 5 }
        made.frame.setContentSize(NSSize(width: width, height: 900))
        if showing { made.show(PluginsPage().modifier(PluginsPresentation())) }
        return made
    }

    var store: PluginsStore { stores.plugins }
    var search: NSTextField? {
        hosting.testDescendants.lazy.compactMap { $0 as? NSTextField }.first { $0.accessibilityIdentifier() == "plugins-search" }
    }
    var install: PluginInstall? { if case .install(let install) = store.dialog { install } else { nil } }

    func shown(_ id: String) -> NSObject? { AX.find(id, in: frame.attachedSheet) }

    func host(_ name: String) throws -> String {
        try #require(stores.hosts.commandTargets().first { $0.name == name }?.id)
    }

    func open(_ id: String, _ command: PluginCommand = .install, host: String? = nil) async throws -> PluginInstall {
        store.update { $0.run(id: id, command: command, host: host) }
        try await until { shown("plugin-cancel") != nil }
        try await until { install?.targets.contains { !$0.blocked } == true }
        return try #require(install)
    }

    func pressSheet(_ id: String) async throws {
        try await until { shown(id).map(AX.enabled) == true }
        AX.press(try #require(shown(id)))
    }
}

@MainActor @Suite(.serialized) struct PluginsPageTests {
    @Test func rowsSayWhatThePluginIsAndWhereItIs() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        try await s.until { s.element("plugin-row-postgresql") != nil }
        for row in s.store.snapshot.rows {
            let item = try #require(s.element("plugin-row-\(row.id)"))
            #expect(AX.name(item) == [row.name, row.summary, row.place, row.source, row.status, row.note].compactMap(\.self).joined(separator: ", "))
            #expect(s.element("plugin-button-\(row.id)").map(AX.name) == row.button?.title)
        }
        #expect(s.element("plugins-title").map(AX.name) == L("ui-plugins-all"))
        #expect(s.element("plugins-checked").map(AX.value) == s.store.snapshot.checked)
        #expect(s.element("plugins-check") != nil && s.element("plugins-retry") == nil)
        try await s.press("plugin-row-redis")
        try await s.until { s.store.snapshot.selected == "redis" && s.element("plugin-row-redis").map(AX.selected) == true }
    }

    @Test(arguments: [CGFloat(780), 1000])
    func summaryHidesWhenNarrow(_ width: CGFloat) async throws {
        let s = try await StoreScene.plugins(width: width)
        defer { s.close() }
        try await s.until { AX.texts(in: s.frame).contains(L("plugin-view-name")) }
        #expect(AX.texts(in: s.frame).contains(L("plugin-view-summary")) == (width == 1000))
        s.window.dockAuto["plugins"] = [.leading]
        try await s.until { !AX.texts(in: s.frame).contains(L("plugin-view-summary")) }
    }

    @Test func aFailedCheckOffersToRetry() async throws {
        let s = try await StoreScene.plugins(.failures)
        defer { s.close() }
        let issue = try #require(s.store.snapshot.issue)
        try await s.until { AX.texts(in: s.frame).contains(issue.message) }
        #expect(s.element("plugins-checked") == nil)
        #expect(s.element("plugins-retry").map(AX.name) == L("ui-retry"))
    }

    @Test func filtersAndSearchReachTheList() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        s.show(HStack(spacing: 0) {
            PluginsSidebar().frame(width: 224)
            PluginsPage()
        })
        let counts = s.store.snapshot.counts
        for (id, count) in [("all", counts.all), ("installed", counts.installed), ("updates", counts.updates), ("hosts", counts.hosts), ("local", counts.local)] {
            try await s.press("plugins-filter-\(id)")
            try await s.until { s.element("plugins-filter-\(id)").map(AX.selected) == true && s.store.snapshot.rows.count == Int(count) }
        }
        try await s.until { s.search != nil }
        #expect(s.frame.makeFirstResponder(s.search))
        let editor = try #require(s.search?.currentEditor() as? NSTextView)
        editor.insertText("nothing", replacementRange: editor.selectedRange())
        try await s.until { s.store.snapshot.empty != nil }
        let empty = try #require(s.store.snapshot.empty)
        try await s.until { AX.texts(in: s.frame).contains(empty) && s.element("plugin-row-catppuccin") == nil }
        s.store.update { $0.setQuery(query: "") }
        try await s.until { s.element("plugin-row-catppuccin") != nil && s.search?.stringValue == "" }
    }

    @Test func theRailNamesFiltersAndOpensTheSearch() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        s.show(PluginsSidebar(compact: true).frame(width: 52))
        try await s.until { s.element("plugins-filter-updates") != nil }
        #expect(s.element("plugins-filter-updates").map(AX.name) == "\(L("plugin-list-update")) · \(s.store.snapshot.counts.updates)")
        try await s.press("plugins-filter-updates")
        #expect(s.store.snapshot.filter == .updates)
        try await s.press("plugins-search")
        #expect(s.window.searchesPlugins)
        s.show(PluginsSidebar().frame(width: 224))
        try await s.until { !s.window.searchesPlugins && s.search?.currentEditor() != nil }
    }

    @Test func detailLeavesOutWhatThePluginHasNot() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        s.show(PluginDetailPanel().frame(width: 320))
        s.store.update { $0.select(id: "catppuccin") }
        try await s.until { s.element("plugin-detail-uninstall") != nil }
        let theme = try #require(s.store.snapshot.detail)
        #expect(theme.hosts == nil && theme.commands.isEmpty)
        for item in theme.themes { #expect(s.element("plugin-theme-\(item.title)") != nil) }
        #expect(!AX.texts(in: s.frame).contains(L("plugin-home-host")) && !AX.texts(in: s.frame).contains(L("ui-quick")))
        s.store.update { $0.select(id: "docker-commands") }
        try await s.until { s.element("plugin-command-0") != nil }
        #expect(s.element("plugin-detail-name").map(AX.name) == s.store.snapshot.detail?.name)
        #expect(!AX.texts(in: s.frame).contains(L("ui-plugins-themes")))
    }

    @Test func aHostOpensThePageOfThePlugin() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        s.show(PluginDetailPanel().frame(width: 320))
        s.store.update { $0.select(id: "postgresql") }
        let db = try s.host("prod-db-01")
        try await s.until { s.element("plugin-host-\(db)") != nil }
        let row = try #require(s.store.snapshot.detail?.hosts?.rows.first { $0.host == db })
        #expect(s.element("plugin-host-\(db)").map(AX.name) == "\(row.name), \(row.text)")
        try await s.press("plugin-host-\(db)")
        #expect(s.fixture.model.page == .manage)
        s.show(ManagePage().modifier(ManagePresentation()))
        try await s.until { s.stores.manage.snapshot.connection == db }
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.plugins.pane.selected == "postgresql" }
    }

    @Test func tickingHostsCountsThemOnTheButton() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        let install = try await s.open("postgresql")
        let ticket = install.confirm.ticket
        #expect(install.confirm.ready == false && s.shown("plugin-confirm").map(AX.enabled) == false)
        let web = try [s.host("prod-web-01"), s.host("prod-web-02")]
        for (index, host) in web.enumerated() {
            try await s.pressSheet("plugin-target-\(host)")
            try await s.until {
                s.install?.targets.filter(\.on).count == index + 1
                    && s.shown("plugin-confirm").map(AX.name) == s.install?.confirm.spokenAction
                    && s.shown("plugin-target-count").map(AX.value) == s.install?.targetCount
            }
        }
        for target in try #require(s.install).targets {
            let item = try #require(s.shown("plugin-target-\(target.host)"))
            #expect(AX.enabled(item) == !target.blocked)
            #expect(AX.name(item) == [target.name, target.os, target.detail ?? target.note].filter { !$0.isEmpty }.joined(separator: ", "))
        }
        let before = try #require(s.install?.confirm.action)
        try await s.fixture.waitUntil(seconds: 6) { s.shown("plugin-confirm").map(AX.enabled) == true }
        #expect(s.install?.confirm.action != before)
        s.store.update { $0.setVersion(ticket: ticket, index: 2) }
        #expect(s.install?.confirm.ready == false && s.install?.confirm.action == before)
        try await s.until { s.shown("plugin-confirm").map(AX.enabled) == false }
        try await s.fixture.waitUntil(seconds: 6) { s.shown("plugin-confirm").map(AX.enabled) == true }
        #expect(s.install?.confirm.ticket == ticket)
    }

    @Test func anotherVersionBlocksHosts() async throws {
        let s = try await StoreScene.plugins(.refusals)
        defer { s.close() }
        _ = try await s.open("redis")
        let web = try s.host("prod-web-01")
        try await s.until { s.install?.targets.first { $0.host == web }?.blocked == false }
        try await s.pressSheet("plugin-target-\(web)")
        try await s.until { s.install?.targets.first { $0.host == web }?.on == true }
        try await s.pressSheet("plugin-version")
        let index = try #require(s.install?.versions?.choices.first { $0.title.hasPrefix("8.4") }?.index)
        let sheet = try #require(s.frame.attachedSheet)
        try await s.until { AX.find("plugin-version-\(index)", in: sheet) != nil }
        AX.press(try #require(AX.find("plugin-version-\(index)", in: sheet)))
        try await s.until { s.shown("plugin-target-\(web)").map(AX.enabled) == false }
        let target = try #require(s.install?.targets.first { $0.host == web })
        #expect(target.blocked && !target.on && !target.note.isEmpty)
        #expect(s.install?.confirm.ready == false)
    }

    @Test func returnDoesNotInstall() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        _ = try await s.open("postgresql")
        try await s.pressSheet("plugin-target-\(s.host("prod-web-01"))")
        try await s.fixture.waitUntil(seconds: 6) { s.shown("plugin-confirm").map(AX.enabled) == true }
        #expect(s.shown("plugin-cancel").map(AX.name) == L("ui-cancel"))
        try s.key(NSCarriageReturnCharacter, kVK_Return, in: s.frame.attachedSheet)
        try await s.until { s.store.dialog == nil && s.frame.attachedSheet == nil }
        #expect(s.store.snapshot.rows.allSatisfy { !$0.busy })
    }

    @Test(arguments: ["redis", "postgresql"])
    func portsStartUntickedAndAreSent(_ plugin: String) async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        let recorder = RecordedPlugins(unsafeFromHandle: s.fixture.app.plugins().uniffiCloneHandle())
        let store = PluginsStore(plugins: recorder, bridge: s.fixture.bridge)
        store.update { $0.run(id: plugin, command: .install, host: nil) }
        guard case .install(let opened) = store.dialog else { throw Fixture.NoConnection() }
        let web = try s.host("prod-web-01")
        store.update { $0.setTarget(ticket: opened.confirm.ticket, host: web, on: true) }
        s.show(PluginsSheet(ticket: opened.confirm.ticket).environment(store))
        func confirm() -> PluginConfirm? { if case .install(let install) = store.dialog { install.confirm } else { nil } }
        try await s.fixture.waitUntil(seconds: 6) { confirm()?.ready == true }
        let port = try #require(confirm()?.ports.first)
        let id = "plugin-port-\(port.index)"
        try await s.until { AX.texts(in: s.frame).contains(port.detail) }
        if port.offered {
            #expect(AX.value(try #require(s.element(id))) == "0")
            try await s.press(id)
        } else {
            #expect(s.element(id) == nil)
        }
        try await s.press("plugin-confirm")
        #expect(recorder.ports.withLock { $0 } == (port.offered ? [port.index] : []))
    }

    @Test func theWorkGoesOnWithoutItsDialog() async throws {
        let s = try await StoreScene.plugins(.installing)
        defer { s.close() }
        let web = try [s.host("prod-web-01"), s.host("prod-web-02")]
        s.fixture.app.mockPluginsInstall(id: "postgresql", hosts: web)
        #expect(s.store.dialog == nil)
        s.show(HStack(spacing: 0) {
            PluginsPage()
            PluginDetailPanel().frame(width: 320)
        })
        s.store.update { $0.select(id: "postgresql") }
        let rows = { s.store.snapshot.detail?.hosts?.rows ?? [] }
        try await s.fixture.waitUntil(seconds: 12) { rows().first { $0.host == web[1] }?.alert == true }
        let failed = try #require(rows().first { $0.host == web[1] })
        #expect(rows().first { $0.host == web[0] }?.busy == true)
        #expect(s.store.snapshot.rows.first { $0.id == "postgresql" }?.busy == true)
        try await s.until { AX.texts(in: s.frame).contains(failed.note ?? "") }
        #expect(s.element("plugin-row-postgresql").map(AX.name)?.contains(s.store.snapshot.rows[0].status) == true)
        #expect((s.element("plugin-retry-\(web[1])") != nil) == (failed.button != nil))
        _ = s.fixture.app.mockPluginRelease(connection: web[0])
        try await s.fixture.waitUntil(seconds: 8) { rows().allSatisfy { !$0.busy } }
    }

    @Test func removingAThemeInUseAsksFirst() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        try await s.fixture.model.settings.setTheme("catppuccin/mocha")
        s.store.update { $0.run(id: "catppuccin", command: .uninstall, host: nil) }
        guard case .remove(let ticket, let title, _, let action) = s.store.dialog else { Issue.record("Missing question"); return }
        try await s.until { s.shown("plugin-remove-confirm").map(AX.name) == action }
        #expect(AX.texts(in: s.frame.attachedSheet!).contains(title))
        try await s.pressSheet("plugin-remove-cancel")
        try await s.until { s.store.dialog == nil }
        s.store.update { $0.answer(ticket: ticket, accept: true, ports: []) }
        #expect(s.store.snapshot.rows.first { $0.id == "catppuccin" }?.dot != .offline)
    }

    @Test func fileChoiceReachesTheModel() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        let picker = PickerDouble(nil)
        await s.store.pickFile(picker)
        #expect(s.store.dialog == nil)
        picker.answer = "/missing/rokan-plugin.tar.gz"
        await s.store.pickFile(picker)
        #expect(picker.asked.count == 2)
        #expect(picker.asked.allSatisfy { !$0.directory && $0.types == [.gzip] && !$0.showHidden })
        try await s.until { if case .refused = s.store.dialog { true } else { false } }
        try await s.until { s.shown("plugin-refused-confirm") != nil }
        #expect(s.shown("plugin-refused-cancel") == nil)
        #expect(s.shown("plugin-refused-confirm").map(AX.name) == L("ui-close"))
        try await s.pressSheet("plugin-refused-confirm")
        try await s.until { s.store.dialog == nil }
    }

    @Test func readerReturnsFocusToTheFileInTheInstallSheet() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        let install = try await s.open("postgresql")
        let sheet = try #require(s.frame.attachedSheet)
        let file = try #require(install.confirm.files.files.first)
        let id = "plugin-files"
        #expect(s.shown("plugin-file-\(file.index)") == nil)
        try await s.pressSheet(id)
        try await s.until { AX.find("plugin-reader-back", in: sheet.attachedSheet) != nil }
        let reader = try #require(sheet.attachedSheet)
        let text = await s.store.file(ticket: install.confirm.ticket, index: file.index)
        try #require(!text.isEmpty)
        try await s.until { AX.texts(in: reader).contains(text) }
        AX.press(try #require(AX.find("plugin-reader-back", in: reader)))
        try await s.until { sheet.attachedSheet == nil }
        #expect(s.frame.attachedSheet === sheet && s.install?.confirm.ticket == install.confirm.ticket)
        try await s.until { s.shown(id).map { AX.get($0, "isAccessibilityFocused", legacy: "AXFocused") as? Bool == true } == true }
        try await s.pressSheet("plugin-cancel")
        try await s.until { s.frame.attachedSheet == nil && s.store.dialog == nil }
    }

    @Test func anUpdateListsWhatChanges() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        let install = try await s.open("redis", .update)
        #expect(install.confirm.wide && s.shown("plugin-version") == nil && s.shown("plugin-files") == nil)
        let changed = try #require(install.confirm.files.files.first { $0.changed })
        try await s.until { s.shown("plugin-file-\(changed.index)") != nil }
        #expect(s.install?.targets.allSatisfy(\.on) == true)
    }

    @Test func aClosedTicketAnswersNothing() async throws {
        let s = try await StoreScene.plugins()
        defer { s.close() }
        let old = try await s.open("postgresql").confirm
        s.store.update { $0.close(ticket: old.ticket) }
        try await s.until { s.frame.attachedSheet == nil }
        let new = try await s.open("postgresql").confirm
        #expect(old.ticket != new.ticket)
        s.store.update { $0.close(ticket: old.ticket) }
        #expect(s.install?.confirm.ticket == new.ticket)
    }

    @Test func onlyReaderSidebarFadesInsidePluginDialogs() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        s.store.update { $0.run(id: "postgresql", command: .install, host: nil) }
        let confirm = try #require(s.install?.confirm)
        func checkScrollers(fades: Int) async throws {
            try await s.until { s.hosting.testDescendants.contains { $0 is NSScrollView } }
            #expect(s.hosting.testDescendants.filter { $0 is EdgeFade }.count == fades)
        }
        s.show(PluginsSheet(ticket: confirm.ticket))
        try await checkScrollers(fades: 0)
        s.show(PluginReader(files: confirm.files, initial: nil, shown: { true }, load: { _ in "" }, back: {}))
        try await checkScrollers(fades: 1)
    }

    @Test func arrowsMoveTheSelection() async throws {
        let ids = ["first", "middle", "last"]
        for focus in [PluginsTable.Focus.row("middle"), .button("middle")] {
            #expect(ids.neighbour(of: focus.id, moving: .up, vertical: true) == "first")
            #expect(ids.neighbour(of: focus.id, moving: .down, vertical: true) == "last")
        }
        let s = try await StoreScene.plugins()
        defer { s.close() }
        try await s.until { s.element("plugin-row-postgresql") != nil }
        try s.click("plugin-row-postgresql")
        try await s.until { s.store.snapshot.selected == "postgresql" }
        let next = s.store.snapshot.rows[1].id
        try s.key(NSDownArrowFunctionKey, kVK_DownArrow)
        try await s.until { s.store.snapshot.selected == next && s.element("plugin-row-\(next)").map(AX.selected) == true }
    }

    @Test func thePageStandsInTheShell() async throws {
        let s = try await ShellScene.make(page: .plugins, scenario: .overview)
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        #expect(await s.fixture.app.mockPluginsPage(scene: .home))
        #expect(s.panels(.plugins).map(\.id) == ["plugins-filter"])
        try await s.until { AX.find("plugin-row-postgresql", in: s.frame) != nil && AX.find("plugins-filter-hosts", in: s.frame) != nil }
        #expect(AX.find("nav-plugins", in: s.frame).map(AX.selected) == true)
        let plugins = s.stores.plugins
        plugins.update { $0.select(id: "postgresql") }
        #expect(s.panels(.plugins).last?.summary == plugins.snapshot.detail?.name)
        try await s.until { AX.find("plugin-detail-install", in: s.frame) != nil }
    }

    @Test func pluginCommandsCanOnlyBeFilledIn() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        let settings = s.fixture.model.settings
        try await settings.saveQuickCommand(id: nil, name: "Disk", command: "df -h ", group: "", click: .fill)
        s.store.update { $0.run(id: "docker-commands", command: .install, host: nil) }
        try await s.until { settings.quickGroups.contains(where: \.plugin) }
        let group = try #require(settings.quickGroups.first { $0.plugin })
        #expect(group.name == "plugin:docker-commands" && group.items.allSatisfy { $0.click == .fill })
        s.show(CommandPanel().frame(width: 320).environment(s.stores.commands))
        let item = group.items[0]
        try await s.until { s.element("quick-row-\(item.id)") != nil }
        #expect(AX.all(in: s.frame).contains { AX.name($0).hasPrefix(group.title) && AX.name($0).hasSuffix(L("ui-plugins-from")) })
        let own = try #require(settings.quickGroups.first { !$0.plugin }?.items.first)
        func actions(_ id: String) -> [String] {
            (s.element("quick-row-\(id)").flatMap { AX.get($0, "accessibilityCustomActions") as? [NSAccessibilityCustomAction] } ?? []).map(\.name)
        }
        #expect(actions(own.id).contains(L("ui-batch-execute")))
        #expect(!actions(item.id).contains(L("ui-batch-execute")) && actions(item.id).contains(L("ui-quick-fill")))
        s.show(QuickCommandsSection())
        try await s.until { AX.texts(in: s.frame).contains("Disk") }
        #expect(!AX.texts(in: s.frame).contains(group.title) && !AX.texts(in: s.frame).contains(item.name))
    }

    @Test func themesOfAPluginStandUnderItsName() async throws {
        let s = try await StoreScene.plugins(showing: false)
        defer { s.close() }
        let items = AppearanceSection.themeItems(s.fixture.model.settings.snapshot).items
        let choices = items.map { Choice(value: $0.name, title: $0.title, identifier: $0.name, group: $0.group) }
        let groups = Set(items.compactMap(\.group))
        #expect(groups.count == 1 && choices.lines == choices.count + 1)
        let first = try #require(items.firstIndex { $0.group != nil })
        #expect(choices.heading(before: first) == groups.first && items[first...].allSatisfy { $0.group != nil })
    }
}
