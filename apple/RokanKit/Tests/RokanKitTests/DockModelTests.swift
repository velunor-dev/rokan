import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor final class DockScene {
    let fixture: Fixture
    let window = WindowState()

    var settings: SettingsStore { fixture.model.settings }
    var metrics: Metrics { settings.theme.metrics }
    var line: CGFloat { CGFloat(metrics.separator) / 2 }
    var saves: UInt32 { fixture.app.mockCalls(call: MockCall.saveSettings) }

    func model(_ page: String = "terminal", panels: [String] = ["a", "b", "c"]) -> DockModel {
        let docks: [String: Dock] = ["a": .leading, "b": .bottom, "c": .trailing]
        let catalogue = panels.map { id in
            Panel(id: id, title: id, icon: .selection, dock: docks[id]!, body: { AnyView(EmptyView()) })
        }
        return DockModel(page: page, panels: catalogue, settings: settings, window: window)
    }

    func store(_ edit: @MainActor (inout PageLayout) -> Void) async throws {
        var layout = settled(stored: nil, panels: [])
        edit(&layout)
        try await settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout)).get()
    }

    var stored: PageLayout? { settings.layouts["terminal"] }

    init() async throws {
        (fixture, _) = try await Fixture.stores(Fixture.showcase)
    }

    isolated deinit { fixture.model.shutdown() }
}

@MainActor struct DockModelTests {
    private let s: DockScene
    init() async throws { s = try await DockScene() }

    private static let centerMin = CGSize(width: 360, height: 200)

    @Test func knownDistributionsShowTheirIcons() async throws {
        let theme = s.settings.theme
        let cell = TextCell(identifier: TextCell.usage)
        for id in ["ubuntu", "debian", "centos", "rocky", "almalinux", "fedora", "rhel", "opensuse", "arch", "alpine", "linuxmint", "other"] {
            var reading = usage("host")
            reading.osLogo = id
            reading.osVersion = "12"
            reading.osShortText = "Linux 12"
            let content = UsageContent.make(reading, column: "os", title: "OS")
            cell.show(content, host: "host", column: "os", theme: theme)
            #expect((cell.imageView?.image != nil) == (id != "other"))
            #expect(cell.label.stringValue == (id == "other" ? "Linux 12" : "12"))
        }
    }

    @Test func sizesFollowTheScaleAndStoreUnscaledPoints() async throws {
        let area = CGSize(width: 1000, height: 700)
        let upper = try #require(s.model().limits(.leading, in: area, centerMin: Self.centerMin, auto: [])).upperBound
        await s.model().resize(.leading, to: 5000, in: area, centerMin: Self.centerMin, auto: [])
        #expect(s.stored?.leading.size == UInt32((upper / CGFloat(s.metrics.scale)).rounded()))
        await s.model().resize(.bottom, to: 10, in: area, centerMin: Self.centerMin, auto: [])
        #expect(s.stored?.bottom.size == 160)
        let wide = CGSize(width: 2000, height: 700)
        await s.model().resize(.trailing, to: 10, in: wide, centerMin: Self.centerMin, auto: [])
        #expect(s.stored?.trailing.size == 288)
        await s.model().resize(.trailing, to: 5000, in: wide, centerMin: Self.centerMin, auto: [])
        #expect(s.stored?.trailing.size == 480)
        try await s.settings.setUiScale(130)
        let bottom = s.model()
        let minimum = CGSize(width: 2000, height: Self.centerMin.height + CGFloat(s.metrics.dockMin) + s.line)
        let limits = try #require(bottom.limits(.bottom, in: minimum, centerMin: Self.centerMin, auto: []))
        #expect(limits.lowerBound == limits.upperBound && abs(limits.lowerBound - CGFloat(s.metrics.dockMin)) < 0.001)
        try await s.settings.setUiScale(150)
        let scale = CGFloat(s.metrics.scale)
        let model = s.model()
        await model.resize(.leading, to: 240 * scale + 1, in: CGSize(width: 3000, height: 2000), centerMin: Self.centerMin, auto: [])
        #expect(s.stored?.leading.size == 240 && model.size(.leading) == 240 * scale)
    }

    @Test func movingToAnAutoCollapsedDockRevealsTheFocusedPanel() async throws {
        let model = s.model()
        let width = CGFloat(s.metrics.sidebarWidth + s.metrics.detailWidth) + Self.centerMin.width - 1
        let area = CGSize(width: width, height: 2000)
        let auto = { model.autoCollapsed(area: area, centerMin: Self.centerMin) }
        #expect(auto().contains(.trailing))
        await model.move("b", to: .trailing)
        #expect(model.active(in: .trailing)?.id == "b" && !model.collapsed(.trailing, auto: auto()))
    }

    @Test func anOversizedDockGivesTheExtraBackBeforeItGivesWay() async throws {
        let scale = CGFloat(s.metrics.scale)
        let (leading, trailing, bottom) = (CGFloat(s.metrics.sidebarWidth), CGFloat(s.metrics.detailWidth), CGFloat(s.metrics.bottomHeight))
        let cases: [(dock: Dock, panels: [String], standard: CGFloat, edge: CGFloat, collapsed: Bool)] = [
            (.leading, ["a"], leading, 360 + leading, false),
            (.trailing, ["c"], trailing, 360 + trailing, false),
            (.trailing, ["a", "c"], trailing, 360 + trailing, true),
            (.bottom, ["b"], bottom, 200 + bottom + s.line, false),
        ]
        for c in cases {
            let model = s.model(panels: c.panels)
            let area = { (extent: CGFloat) in
                c.dock == .bottom ? CGSize(width: 2000, height: extent) : CGSize(width: extent, height: 2000)
            }
            let auto = { (extent: CGFloat) in model.autoCollapsed(area: area(extent), centerMin: Self.centerMin) }
            let room = { (extent: CGFloat) in extent - c.edge + c.standard }
            try await s.store { $0.leading.collapsed = c.collapsed }
            let byDefault = (auto(c.edge - 1), auto(c.edge))
            #expect(byDefault == ([c.dock], []), "\(c.dock) \(c.panels)")

            try await s.store {
                $0[c.dock].size = 1400
                $0.leading.collapsed = c.collapsed
            }
            #expect(auto(1000) == [], "\(c.dock) \(c.panels)")
            let cap = c.dock == .trailing ? CGFloat(s.metrics.detailMax) : room(1000)
            #expect(abs(model.size(c.dock, in: area(1000), centerMin: Self.centerMin) - cap) < 0.001, "\(c.dock)")
            #expect(auto(c.edge) == [], "\(c.dock) \(c.panels)")
            #expect(abs(model.size(c.dock, in: area(c.edge), centerMin: Self.centerMin) - c.standard) < 0.001, "\(c.dock)")
            #expect(auto(c.edge - 1) == [c.dock], "\(c.dock) \(c.panels)")
            #expect(s.stored?[c.dock].size == 1400)

            try await s.store {
                $0[c.dock].size = 170
                $0.leading.collapsed = c.collapsed
            }
            let minimum = c.dock == .trailing ? CGFloat(s.metrics.detailMin) : 170 * scale
            #expect(model.size(c.dock, in: area(1000), centerMin: Self.centerMin) == minimum)
        }
    }

    @Test func autoCollapseOfTheBottomDock() async throws {
        let model = s.model()
        let needed = 200 + CGFloat(s.metrics.bottomHeight) + s.line
        let short = CGSize(width: 2000, height: needed - 1)
        #expect(model.autoCollapsed(area: short, centerMin: Self.centerMin) == [.bottom])
        #expect(model.autoCollapsed(area: CGSize(width: 2000, height: needed), centerMin: Self.centerMin) == [])
        s.window.maximized.insert("terminal")
        #expect(model.autoCollapsed(area: short, centerMin: Self.centerMin) == [])
        s.window.maximized.remove("terminal")
        await model.toggle(.bottom)
        #expect(model.autoCollapsed(area: short, centerMin: Self.centerMin) == [])
    }

    @Test func toggleWhileAutoCollapsedShowsTheDockWithoutStoringIt() async throws {
        let model = s.model(panels: ["a", "b"])
        let narrow = CGSize(width: CGFloat(s.metrics.sidebarWidth) + 360 - 1, height: 2000)
        let auto = model.autoCollapsed(area: narrow, centerMin: Self.centerMin)
        #expect(auto == [.leading] && model.collapsed(.leading, auto: auto))
        s.window.dockAuto["terminal"] = auto
        let saves = s.saves
        await model.toggle(.leading)
        #expect(s.saves == saves && s.stored?.leading.collapsed != true)
        #expect(model.autoCollapsed(area: narrow, centerMin: Self.centerMin) == [])
        s.window.dockAuto["terminal"] = []
        await model.toggle(.leading)
        #expect(s.saves == saves)
        #expect(model.autoCollapsed(area: narrow, centerMin: Self.centerMin) == [.leading])
        #expect(model.autoCollapsed(area: CGSize(width: 2000, height: 2000), centerMin: Self.centerMin) == [])
    }

    @Test func shortcutsIgnoreADockWithoutPanels() async throws {
        let model = s.fixture.model
        model.page = .overview
        let registry = ShortcutRegistry()
        for (action, dock) in [(ShortcutAction.toggleSidebar, Dock.leading), (.toggleBottomPanel, .bottom), (.toggleRightPanel, .trailing)] {
            registry.register(action) {
                let page = model.page
                Task { await s.window.toggleDock(dock, page: page, settings: s.settings) }
            }
        }
        s.window.liveDocks["overview"] = [.leading]
        let before = s.saves
        registry.perform(.toggleBottomPanel)
        registry.perform(.toggleRightPanel)
        registry.perform(.toggleSidebar)
        try await s.fixture.waitUntil { s.settings.layouts["overview"]?.leading.collapsed == true }
        #expect(s.saves == before + 1 && s.settings.layouts["overview"]?.bottom.collapsed == false)
        #expect(s.settings.layouts["overview"]?.trailing.collapsed == false)
        registry.perform(.toggleSidebar)
        try await s.fixture.waitUntil { s.settings.layouts["overview"]?.leading.collapsed == false }
        #expect(s.saves == before + 2)
    }

    @Test func aFailedWriteShowsInLayoutStatus() async throws {
        let model = s.model()
        s.fixture.app.mockFailNext(call: MockCall.saveSettings)
        await model.toggle(.leading)
        #expect(s.window.layoutStatus.error != nil && model.collapsed(.leading, auto: []))
        await model.toggle(.leading)
        #expect(s.window.layoutStatus.error == nil && !model.collapsed(.leading, auto: []))
    }
}
