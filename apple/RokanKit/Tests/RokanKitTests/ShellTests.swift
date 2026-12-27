// Tests shell navigation, notifications and status text. Serialize access to shared accessibility state
// and order the window in before opening a popover because AppKit requires a visible anchor.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct ShellTests {
    @Test func polishScalePresets() {
        #expect(ScaleCards.scales(for: 100) == [90, 100, 110])
        #expect(ScaleCards.scales(for: 125) == [90, 100, 110, 125])
    }

    @Test func navigationBadgesNeverReserveWidth() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        func widths(_ count: Int) -> [CGFloat] {
            TopBar.pages(tabs: count, forwards: UInt32(count), costs: UInt32(count)).map { choice in
                let tab = TabChoice(choice: choice, selected: count > 0, segment: nil) {}
                return NSHostingView(rootView: tab.fixedSize().environment(fixture.model.settings)).fittingSize.width
            }
        }
        for scale: UInt32 in [80, 100, 150] {
            let settings = fixture.model.settings
            try await settings.setUiScale(scale)
            let plain = TopBar.pages(tabs: 0, forwards: 0, costs: 0).map { page in
                let choice = Choice(value: page.value, title: page.title, identifier: page.identifier)
                let tab = TabChoice(choice: choice, selected: false, segment: nil) {}
                return NSHostingView(rootView: tab.fixedSize().environment(settings)).fittingSize.width
            }
            for count in [0, 1, 99, 1000] {
                #expect(widths(count) == plain)
            }
        }
    }

    @Test func polishTabMenuTargets() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        var closed: [String] = []
        let entries = TabBar.closeMenu(["a", "b", "c", "d"], tab: "b", settings: settings) { closed.append($0) }
        #expect(entries.map(\.shortcut) == ["⌥⌘W", nil, nil, nil, nil])
        for (item, ids) in zip(entries.filter { !$0.divider }, [["b"], ["a", "c", "d"], ["a"], ["c", "d"]]) {
            closed = []
            item.action()
            #expect(closed == ids)
        }
        func enabled(_ tab: String, _ tabs: [String]) -> [Bool] {
            TabBar.closeMenu(tabs, tab: tab, settings: settings) { _ in }.filter { !$0.divider }.map(\.enabled)
        }
        #expect(enabled("a", ["a"]) == [true, false, false, false])
        #expect(enabled("a", ["a", "b"]) == [true, true, false, true])
        #expect(enabled("b", ["a", "b"]) == [true, true, true, false])
        for (key, shown) in [("K", "⌥⌘K"), ("", nil)] as [(String, String?)] {
            try await settings.setShortcut(.closeTab, key: key, modifiers: key.isEmpty ? [] : [.primary, .alt])
            #expect(TabBar.closeMenu(["a"], tab: "a", settings: settings) { _ in }.first?.shortcut == shown)
        }
    }

    @Test func everySidebarStartsWithTheSameBox() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        func box(_ page: AppPage, _ id: String) async throws -> CGRect {
            scene.fixture.model.page = page
            try await scene.until { scene.field(id) != nil || AX.find(id, in: scene.frame) != nil }
            scene.hosting.layoutSubtreeIfNeeded()
            let field = scene.field(id)
            return try field.map { scene.frame.convertToScreen($0.convert($0.bounds, to: nil)) } ?? #require(AX.frame(id, in: scene.frame))
        }
        let field = try await box(.overview, "sidebar-filter")
        for (page, id) in [(AppPage.transfers, "transfers-filter"), (.forwards, "forwards-filter"), (.containers, "container-host-filter")] {
            #expect(try await box(page, id) == field, "\(page)")
        }
        let picker = try await box(.manage, "manage-host")
        let dock = try #require(AX.frame("dock-leading", in: scene.frame))
        let (theme, inset) = (scene.settings.theme, scene.settings.theme.spacing(1))
        let height = CGFloat(theme.metrics.h32)
        #expect(picker == CGRect(x: dock.minX + inset, y: field.midY - height / 2, width: dock.width - 2 * inset, height: height))
    }

    @Test(arguments: [false, true]) func polishManageEmptyStates(hasHosts: Bool) async throws {
        let (fixture, stores) = try await Fixture.stores(.populated(connections: hasHosts ? 3 : 0, groups: 0))
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { !stores.hosts.snapshot.loading && (stores.hosts.snapshot.total > 0) == hasHosts }
        let view = HStack {
            ManageSidebar().frame(width: 224)
            ManagePage()
        }
        .environment(stores.manage).environment(stores.hosts).environment(stores.sessions).environment(stores.monitor)
        .environment(stores.editor).environment(fixture.model).environment(fixture.model.settings).environment(WindowState())
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        AX.enable(true)
        defer { window.close(); AX.enable(false) }
        window.contentView = NSHostingView(rootView: view)
        try await fixture.waitUntil {
            window.contentView?.layoutSubtreeIfNeeded()
            return AX.texts(in: window).contains(L(hasHosts ? "ui-manage-select-host" : "ui-manage-no-hosts"))
        }
        let picker = try #require(AX.find("manage-host", in: window))
        #expect(AX.value(picker) == L("ui-manage-choose"))
        #expect(AX.enabled(picker) == hasHosts)
        #expect((AX.find("manage-add-host", in: window) != nil) == !hasHosts)
        let service = try #require(AX.find("manage-services", in: window))
        #expect(!AX.enabled(service))
        #expect(!AX.selected(service))
    }

    @Test func polishSpinnerDefaultAndExplicitSize() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let spinner = Spinner().environment(fixture.model.settings).environment(WindowState())
        let side = CGFloat(fixture.model.settings.theme.metrics.iconSmall)
        let host = NSHostingController(rootView: spinner)
        #expect(host.sizeThatFits(in: CGSize(width: 420, height: 240)) == CGSize(width: side, height: side))
        #expect(host.sizeThatFits(in: CGSize(width: 24, height: 24)) == CGSize(width: 24, height: 24))
    }

    @Test func polishProcessBars() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        for (level, color) in [(MonitorLevel.normal, ThemeColorName.data), (.high, .statusWarn), (.alert, .statusAlert)] {
            let fill = try #require(ProcessUsageCell.fill(800, level, theme: theme))
            #expect(fill.fraction == 0.8)
            #expect(fill.color == theme.nsColor(color).withAlphaComponent(0.24))
        }
        #expect(ProcessUsageCell.bar(nil, .normal) == nil)
        #expect(ProcessUsageCell.bar(3200, .alert)?.fraction == 1)
    }

    @Test(arguments: [
        AppError.Failed(message: "reason"), AppError.Cloud(message: "reason", action: .account),
        AppError.Unapproved(message: "reason", group: "web"), StoreError(message: "reason")
    ] as [any Error])
    func failedPickShowsTheMessageOfAnyError(_ error: any Error) async {
        let status = PickStatus()
        await status.run { throw error }.value
        #expect(status.error == "reason")
    }

    @Test func polishImmediatePickAndRollback() async {
        let status = PickStatus()
        let first = status.run(pending: true) {}
        #expect(status.value(false))
        let second = status.run(pending: false) { throw AppError.Failed(message: "error") }
        #expect(!status.value(true))
        await first.value
        await second.value
        #expect(status.value(true))
        #expect(status.error == "error")
    }

    @Test func pageArrowsAndCounts() {
        let tabs = TopBar.pages(tabs: 4, forwards: 1, costs: 2)
        let pages = tabs.map(\.value)
        #expect(pages == [.overview, .terminal, .containers, .manage, .forwards, .costs])
        #expect(tabs.map(\.detail) == [nil, "4", nil, nil, "1", "2"])
        #expect(TopBar.pages(tabs: 0, forwards: 0, costs: 0).allSatisfy { $0.detail == nil })
        #expect(pages.neighbour(of: .overview, moving: .right) == .terminal)
        #expect(pages.neighbour(of: .forwards, moving: .left) == .manage)
        #expect(pages.neighbour(of: .costs, moving: .right) == nil)
        #expect(pages.neighbour(of: .overview, moving: .left) == nil)
        for page: AppPage in [.transfers, .ai, .settings] {
            #expect(pages.neighbour(of: page, moving: .right) == .overview)
            #expect(pages.neighbour(of: page, moving: .left) == .costs)
        }
        #expect(pages.neighbour(of: .overview, moving: .up) == nil)
    }

    @Test func theSearchFieldClearsTheNavAndTheTrailingItems() {
        for width: CGFloat in [1440, 1280, 1152, 1024, 960] {
            let box = TopBarLayout.search(width: width, preferred: 360, after: 432, before: width - 336, margin: 12)
            #expect(box.lowerBound >= 444 && box.upperBound <= width - 348)
            #expect(box.upperBound - box.lowerBound == min(360, width - 348 - 444))
            if width >= 1280 { #expect(box.lowerBound + box.upperBound == width) }
            if width == 1440 { #expect(box == 540...900) }
            if width == 960 { #expect(box == 444...612) }
        }
    }

    @Test func narrowNavigationMovesTheSelectedTailIntoMore() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        try await scene.fixture.speaking("en") {
            scene.window.leadingInset = 100
            scene.resize(900)
            try await scene.until { scene.window.size.width == 900 }
            let narrowTerminal = try #require(AX.frame("topbar-local-terminal", in: scene.frame)).width
            let more = try #require(AX.find("nav-more", in: scene.frame))
            #expect(AX.name(more) == "More pages")
            #expect(!AX.selected(more))
            let ids = TopBar.pages(tabs: 0, forwards: 0, costs: 0).map(\.identifier)
            let visible = ids.filter { AX.find($0, in: scene.frame) != nil }
            #expect(!visible.isEmpty && visible.count < ids.count)
            #expect(visible == Array(ids.prefix(visible.count)))
            let icons = try ["nav-transfers", "nav-ai", "nav-plugins", "topbar-notifications", "nav-settings"].map { try #require(AX.frame($0, in: scene.frame)) }
            #expect(zip(icons, icons.dropFirst()).allSatisfy { $0.maxX <= $1.minX } && icons[4].maxX <= scene.frame.frame.maxX, "\(icons)")
            scene.fixture.model.page = .forwards
            try await scene.until { AX.find("nav-more", in: scene.frame).map(AX.selected) == true }
            #expect(AX.find("nav-more", in: scene.frame).map(AX.value) == "Port Forwarding")
            for page: AppPage in [.ai, .transfers] {
                scene.fixture.model.page = page
                try await scene.until { AX.find("nav-more", in: scene.frame).map(AX.selected) == false }
                #expect(ids.compactMap { AX.find($0, in: scene.frame) }.allSatisfy { !AX.selected($0) })
            }
            AX.press(try #require(AX.find("nav-more", in: scene.frame)))
            try await scene.until { ids.allSatisfy { AX.find($0, in: scene.frame) != nil } }
            AX.press(try #require(AX.find("nav-forwards", in: scene.frame)))
            try await scene.until { scene.fixture.model.page == .forwards }
            scene.resize(1600)
            try await scene.until { AX.find("nav-forwards", in: scene.frame).map(AX.selected) == true && AX.find("nav-more", in: scene.frame) == nil }
            #expect(try #require(AX.frame("topbar-local-terminal", in: scene.frame)).width > narrowTerminal)
        }
    }

    private func failConnection(_ s: ShellScene) async throws {
        s.fixture.app.mockFailNext(call: MockCall.openSshTerminal)
        let session = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await s.fixture.waitUntil { s.stores.activity.snapshot.entries.contains { $0.session == session && $0.alert } }
    }

    @Test func topBarTrailingItemsComeInOrderWithNames() async throws {
        let s = try await ShellScene.make(samples: ShellScene.samples, page: .terminal)
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        try await s.fixture.speaking("en") {
            let items = [
                ("topbar-local-terminal", "Local Terminal"), ("layout-toggle-leading", "Sidebar, expanded"),
                ("layout-toggle-bottom", "Bottom panel, expanded"), ("layout-toggle-trailing", "Details, expanded"),
                ("nav-transfers", "Transfers"), ("nav-ai", "AI"), ("nav-plugins", "Plugins"), ("topbar-notifications", "Notifications"), ("nav-settings", "Settings"),
            ]
            try await s.until { items.allSatisfy { AX.find($0.0, in: s.frame) != nil } }
            let frames = try items.map { try #require(AX.frame($0.0, in: s.frame)) }
            #expect(frames[1].minX - frames[0].maxX == s.settings.theme.spacing(1))
            #expect(zip(frames, frames.dropFirst()).allSatisfy { $0.maxX <= $1.minX }, "\(frames)")
            #expect(items.map { AX.find($0.0, in: s.frame).map(AX.name) } == items.map(\.1))
            #expect(AX.find("nav-settings", in: s.frame).map(AX.selected) == false)
            s.window.leadingInset = 80
            for width: CGFloat in [1440, 1280, 1152, 1024, 960] {
                s.resize(width)
                try await s.until { s.window.size.width == width }
                let field = try #require(s.field("global-search"))
                let box = s.frame.convertToScreen(field.convert(field.bounds, to: nil))
                let last = try #require(AX.frame("nav-more", in: s.frame) ?? AX.frame("nav-costs", in: s.frame))
                let button = try #require(AX.frame("topbar-local-terminal", in: s.frame))
                #expect(box.width > 0 && last.maxX < box.minX && box.maxX < button.minX, "\(width): \(last), \(box), \(button)")
            }
            s.resize(1440)
            s.fixture.model.page = .settings
            try await s.until { AX.find("nav-settings", in: s.frame).map(AX.selected) == true }
            let toggles = items[1...3].compactMap { AX.find($0.0, in: s.frame) }
            #expect(toggles.map(AX.enabled) == [true, false, false])
            AX.press(try #require(toggles.first))
            try await s.until { s.field("settings-search") == nil && !s.window.showsSettingsSidebar(s.settings) }
            await s.window.toggleDock(.leading, page: .settings, settings: s.settings)
            try await s.until { s.field("settings-search") != nil }
            s.resize(1024)
            try await s.until { s.field("settings-search") == nil }
            s.resize(1120)
            try await s.until { s.field("settings-search") != nil }
        }
    }

    @Test func theSettingsSidebarSlidesOnlyWhenToggled() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        s.fixture.model.page = .settings
        try await s.until { s.window.size.width == 1440 && s.field("settings-search") != nil }
        let rest = try #require(s.field("settings-search")).convert(NSRect.zero, to: nil).minX
        let width = CGFloat(s.settings.theme.metrics.sidebarWidth)
        var steps: [CGFloat] = []
        var pace = Pace()
        let sample = {
            pace.tick()
            if let field = s.field("settings-search") { steps.append(field.convert(NSRect.zero, to: nil).minX - rest) }
        }
        let hidden: @MainActor () -> Bool = { sample(); return s.field("settings-search") == nil }
        let back: @MainActor () -> Bool = { sample(); return steps.last == 0 }
        await s.window.toggleDock(.leading, page: .settings, settings: s.settings)
        try await s.until(hidden)
        #expect(pace.stalled || steps.contains { $0 < -1 && $0 > -width }, "\(steps)")
        (steps, pace) = ([], Pace())
        await s.window.toggleDock(.leading, page: .settings, settings: s.settings)
        try await s.until(back)
        #expect(pace.stalled || steps.contains { $0 < -1 && $0 > -width }, "\(steps)")
        #expect(s.hosting.testDescendants.compactMap { ($0 as? NSClipView)?.bounds.minX }.allSatisfy { $0 == 0 })
        steps = []
        s.resize(1024)
        try await s.until(hidden)
        s.resize(1120)
        try await s.until(back)
        #expect(steps.allSatisfy { $0 == 0 }, "\(steps)")
    }

    @Test func notificationsMarkUnreadAndThePopoverReadsThem() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        try await s.fixture.speaking("en") {
            let unread = { s.fixture.app.activity().state().unreadAlerts }
            let bell = { AX.find("topbar-notifications", in: s.frame) }
            let dock = DockModel(page: "overview", panels: s.panels(.overview), settings: s.settings, window: s.window)
            await dock.toggle(.bottom)
            try await s.until { dock.collapsed(.bottom, auto: s.window.dockAuto["overview"] ?? []) }
            try await failConnection(s)
            #expect(unread() == 1)
            try await s.until { bell().map(AX.value) == "Unread 1" }

            s.frame.orderFrontRegardless()
            AX.press(try #require(bell()))
            try await s.until { unread() == 0 && bell().map(AX.value) == "" && bell().map(AX.selected) == true }
            try await failConnection(s)
            try await s.until { unread() == 0 }
        }
    }

    @Test(arguments: ["nav-transfers", "topbar-notifications"]) func aPageChangeClosesThePopover(of icon: String) async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        let selected = { AX.find(icon, in: s.frame).map(AX.selected) }
        for page: AppPage in [.settings, .overview] {
            AX.press(try #require(AX.find(icon, in: s.frame)))
            try await s.until { selected() == true }
            s.fixture.model.page = page
            try await s.until { selected() == false }
        }
    }

    @Test func theTransfersIconListsThemAndTheAiIconOpensItsPage() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        try await s.fixture.speaking("en") {
            let model = s.fixture.model
            let transfers = s.stores.transfers
            let find = { AX.find($0, in: s.frame) }
            let list = { find("popover-transfers-pause-all") }
            let place = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0])
            let rows = try ["notes.txt", "backup.tar.gz"].map { try s.fixture.fileID(s.stores.files, named: $0) }
            #expect(await transfers.download(at: place, rows: rows, to: FileManager.default.temporaryDirectory.path).message == nil)
            model.page = .overview
            try await s.until { transfers.snapshot.running == 2 && find("nav-transfers").map(AX.value) == "In progress 2" }
            #expect(find("nav-transfers").map(AX.selected) == false)
            let id = try #require(transfers.pages(nil).row(at: 1)).id

            s.frame.orderFrontRegardless()
            AX.press(try #require(find("nav-transfers")))
            try await s.until { find("popover-transfer-pause-\(id)") != nil && find("nav-transfers").map(AX.selected) == true }
            let center = { AX.frame($0, in: s.frame)?.midX }
            try await s.until { center("popover-transfers-pause-all") == center("popover-transfer-remove-\(id)") }
            AX.press(try #require(find("popover-transfer-pause-\(id)")))
            try await s.until { transfers.row(id)?.state == .paused && find("popover-transfer-resume-\(id)") != nil }
            #expect(list() != nil && model.page == .overview)
            transfers.toggle(.paused)
            transfers.setFilter(TransferFilter(query: "hidden", scope: .all, direction: nil, connection: nil))
            AX.press(try #require(find("popover-transfer-\(id)")))
            try await s.until { list() == nil && model.page == .transfers && transfers.selection == id }
            #expect(transfers.view(.page).selectedIndex != nil && transfers.collapsed.isEmpty)
            #expect(find("nav-transfers").map(AX.selected) == true)

            AX.press(try #require(find("nav-ai")))
            try await s.until { model.page == .ai && find("nav-ai").map(AX.selected) == true }
            #expect(find("nav-transfers").map(AX.selected) == false)

            AX.press(try #require(find("nav-transfers")))
            try await s.until { find("popover-transfers-view-all") != nil }
            AX.press(try #require(find("popover-transfers-view-all")))
            try await s.until { list() == nil && model.page == .transfers }
        }
    }

    @Test func statusBarDot() {
        #expect(StatusBar.dot(connected: 0) == .hollow(.textTertiary))
        #expect(StatusBar.dot(connected: 1) == .filled(.statusOk))
    }

    @Test func spinnerRules() {
        #expect(ActionButton.showsSpinner(busyFor: .milliseconds(299)) == false)
        #expect(ActionButton.showsSpinner(busyFor: .milliseconds(300)) == true)
        #expect(Spinner.animates(windowVisible: false, reduceMotion: false) == false)
        #expect(Spinner.animates(windowVisible: true, reduceMotion: true) == false)
        #expect(Spinner.animates(windowVisible: true, reduceMotion: false) == true)
    }
}
