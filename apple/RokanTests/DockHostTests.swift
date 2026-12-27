// Hosted tests of dock layout, persistence, shortcuts and dragging across the terminal.
// AX container frames enclose the children. Measure at the splitter and header, allowing for the status bar.
// A lone detail can inherit its dock's identifier, so locate it by its Edit button.
// Queue drag and release events before pressing because SwiftUI can enter tracking immediately.
// Option-Command-arrow on a focused tab needs system keyboard navigation, which the fixture cannot enable.
@testable import Rokan
import AppKit
import Observation
import RokanCore
import RokanKit
import RokanTerminal
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct DockHostTests {
    static let summary = "Sample summary"

    static var samples: [Panel] {
        [
            Panel(id: "sample-bottom", title: "Sample 1", icon: .selection, dock: .bottom, summary: summary) {
                AnyView(Text(verbatim: "Sample 1"))
            },
            Panel(id: "sample-trailing", title: "Sample 2", icon: .selection, dock: .trailing) {
                AnyView(Text(verbatim: "Sample 2"))
            },
        ]
    }

    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow

        static func make(page: AppPage = .overview, terminal: Bool = false) async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, samples: DockHostTests.samples)
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 1500, height: 800))
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            if terminal {
                let id = stores.sessions.openLocal()
                try await fixture.waitUntil { stores.sessions.snapshot.sessions.first { $0.id == id }?.status == .connected }
            }
            fixture.model.page = page
            let scene = Scene(fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window)
            let key = try #require(WindowState.layoutPage(page))
            try await scene.until { controller.state.dockAuto[key] == [] && AX.find("dock-leading", in: window) != nil }
            if terminal { try await scene.until { scene.terminal().map { window.firstResponder === $0 } == true } }
            return scene
        }

        var settings: SettingsStore { fixture.model.settings }
        var metrics: Metrics { settings.theme.metrics }
        var state: WindowState { controller.state }
        var saves: UInt32 { fixture.app.mockCalls(call: MockCall.saveSettings) }

        static func leading(in window: NSWindow) -> CGFloat {
            AX.frame("dock-splitter-leading", in: window).map { $0.midX - window.frame.minX } ?? -1
        }

        var sidebarHidden: Bool { AX.find("dock-leading", in: window) == nil }

        var bottom: CGFloat { AX.frame("dock-bottom", in: window).map { $0.maxY - window.frame.minY - CGFloat(metrics.h24) } ?? -1 }

        func inside(_ tab: String, _ dock: String) -> Bool {
            AX.find(dock, in: window).map { AX.all(in: $0).contains { AX.identifier($0) == tab } } ?? false
        }

        func terminal() -> TerminalView? { window.terminal() }

        func field(_ identifier: String) -> NSTextField? {
            window.contentView?.layoutSubtreeIfNeeded()
            var stack = [window.contentView].compactMap { $0 }
            while let view = stack.popLast() {
                if let field = view as? NSTextField, field.accessibilityIdentifier() == identifier { return field }
                stack += view.subviews
            }
            return nil
        }

        func point(_ element: NSObject) -> NSPoint {
            let frame = AX.frame(element)
            return window.convertPoint(fromScreen: NSPoint(x: frame.midX, y: frame.midY))
        }

        @discardableResult func shortcut(
            _ characters: String, _ ignoring: String? = nil, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = .command
        ) -> Bool {
            let event = window.keyEvent(characters, ignoring, keyCode: keyCode, modifiers: modifiers)
            return window.performKeyEquivalent(with: event) || NSApp.mainMenu!.performKeyEquivalent(with: event)
        }

        func commandB() -> Bool { shortcut("b", keyCode: 11) }
        func commandJ() -> Bool { shortcut("j", keyCode: 38) }
        func optionCommandB() -> Bool { shortcut("∫", "b", keyCode: 11, modifiers: [.command, .option]) }

        func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = []) {
            window.send(characters, keyCode: keyCode, modifiers: modifiers)
        }

        func type(_ digits: String) { window.type(digits) }

        func mouse(_ type: NSEvent.EventType, at point: NSPoint, time: TimeInterval) -> NSEvent {
            NSEvent.mouseEvent(
                with: type, location: point, modifierFlags: [], timestamp: time, windowNumber: window.windowNumber, context: nil,
                eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp || type == .rightMouseDown ? 0 : 1
            )!
        }

        func drag(from start: NSPoint, through stops: [NSPoint], release end: NSPoint) {
            var path: [NSPoint] = []
            var last = start
            for stop in stops {
                path += (1...8).map { step in
                    let t = CGFloat(step) / 8
                    return NSPoint(x: last.x + (stop.x - last.x) * t, y: last.y + (stop.y - last.y) * t)
                }
                last = stop
            }
            let time = ProcessInfo.processInfo.systemUptime
            for (index, point) in path.enumerated() {
                NSApp.postEvent(mouse(.leftMouseDragged, at: point, time: time + 0.01 * Double(index + 1)), atStart: false)
            }
            NSApp.postEvent(mouse(.leftMouseUp, at: end, time: time + 0.01 * Double(path.count + 1)), atStart: false)
            window.sendEvent(mouse(.leftMouseDown, at: start, time: time))
        }

        func contextMenu(_ element: NSObject, choose title: String) async throws {
            let at = self.point(element)
            let event = mouse(.rightMouseDown, at: at, time: ProcessInfo.processInfo.systemUptime)
            NSApp.sendEvent(event)
            try await until { window.menuRows.contains { AX.name($0) == title } }
            AX.press(try #require(window.menuRows.first { AX.name($0) == title }))
            try await until { window.actionMenu == nil }
        }
    }

    @Test func commandBTogglesTheLeadingDockOnEveryPage() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let wide = CGFloat(s.metrics.sidebarWidth)
        for page in [AppPage.overview, .terminal, .transfers, .forwards, .manage, .costs, .plugins] {
            s.fixture.model.page = page
            let key = try #require(WindowState.layoutPage(page))
            try await s.until { s.state.dockAuto[key] == [] && abs(Scene.leading(in: s.window) - wide) < 1 }
            #expect(s.commandB())
            try await s.until { s.settings.layouts[key]?.leading.collapsed == true }
            if page == .manage || page == .plugins {
                let button = page == .manage ? "manage-cron" : "plugins-filter-all"
                try await s.until { AX.find("dock-splitter-leading", in: s.window) == nil && AX.find(button, in: s.window) != nil }
            } else {
                try await s.until { s.sidebarHidden }
            }
            #expect(s.commandB())
            try await s.until { s.settings.layouts[key]?.leading.collapsed == false && abs(Scene.leading(in: s.window) - wide) < 1 }
        }
        #expect(s.state.layoutStatus.error == nil)
    }

    @Test func commandJCollapsesAndExpandsTheBottomDock() async throws {
        let s = try await Scene.make(page: .terminal)
        defer { s.close() }
        let (row, tall) = (CGFloat(s.metrics.h32), CGFloat(s.metrics.bottomHeight))
        try await s.until { abs(s.bottom - tall) < 1 }
        AX.press(try await s.element("dock-tab-sample-bottom"))
        try await s.until { s.settings.layouts["terminal"]?.bottom.active == "sample-bottom" }
        #expect(AX.find("dock-bottom-summary", in: s.window) == nil)
        #expect(s.commandJ())
        try await s.until { abs(s.bottom - row) < 1 }
        let summary = try await s.element("dock-bottom-summary")
        #expect([AX.name(summary), AX.value(summary)].contains(Self.summary))
        #expect(s.commandJ())
        try await s.until { abs(s.bottom - tall) < 1 && AX.find("dock-bottom-summary", in: s.window) == nil }
    }

    @Test func optionCommandBHidesAndShowsTheTrailingDock() async throws {
        let s = try await Scene.make(page: .terminal)
        defer { s.close() }
        let toggle = { AX.find("layout-toggle-trailing", in: s.window) }
        try await s.until { AX.find("dock-trailing", in: s.window) != nil && toggle().map(AX.selected) == true }
        #expect(s.optionCommandB())
        try await s.until { AX.find("dock-trailing", in: s.window) == nil && toggle().map(AX.selected) == false }
        #expect(s.settings.layouts["terminal"]?.trailing.collapsed == true)
        AX.press(try #require(toggle()))
        try await s.until { AX.find("dock-trailing", in: s.window) != nil && toggle().map(AX.selected) == true }
        try await s.until { s.settings.layouts["terminal"]?.trailing.collapsed == false }
    }

    @Test func aShortcutActsOnThePageShownWhenItFires() async throws {
        let s = try await Scene.make(page: .terminal)
        defer { s.close() }
        #expect(s.commandB())
        s.fixture.model.page = .overview
        try await s.until { s.settings.layouts["terminal"]?.leading.collapsed == true }
        #expect(s.settings.layout(page: "overview") == nil)
    }

    @Test func topBarEnablesOnlyTheLiveDocks() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let enabled = {
            ["leading", "bottom", "trailing"].compactMap { AX.find("layout-toggle-\($0)", in: s.window) }.map(AX.enabled)
        }
        try await s.until { enabled() == [true, true, false] }
        s.fixture.model.page = .terminal
        try await s.until { enabled() == [true, true, true] }
        s.fixture.model.page = .settings
        try await s.until { enabled() == [true, false, false] && s.sidebarHidden }
    }

    @Test func shortcutsDoNothingWithoutAPanel() async throws {
        let s = try await Scene.make(page: .forwards)
        defer { s.close() }
        let before = s.saves
        #expect(s.commandJ())
        #expect(s.optionCommandB())
        #expect(s.settings.layout(page: "forwards") == nil)
        #expect(s.commandB())
        try await s.until { s.settings.layouts["forwards"]?.leading.collapsed == true }
        #expect(s.saves == before + 1)
        #expect(s.settings.layouts["forwards"]?.bottom.collapsed == false)
        #expect(s.settings.layouts["forwards"]?.trailing.collapsed == false)
    }

    @Test func aRebuiltWindowRestoresSizesAndCollapse() async throws {
        let s = try await Scene.make(page: .terminal)
        defer { s.close() }
        let slots = [PanelSlot(id: "hosts", dock: .leading), PanelSlot(id: "sample-bottom", dock: .bottom), PanelSlot(id: "sample-trailing", dock: .trailing)]
        var layout = settled(stored: nil, panels: slots)
        layout.leading.size = 260
        layout.bottom.collapsed = true
        let result = await s.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout))
        #expect(result.message == nil)

        let model = AppModel(app: s.fixture.app, bridge: s.fixture.bridge)
        let rebuilt = AppDelegate()
        rebuilt.present(model, stores: Stores(app: s.fixture.app, model: model, bridge: s.fixture.bridge), saveFrame: false, reduceMotion: { false }, samples: Self.samples)
        let window = try #require(rebuilt.windowController?.window)
        defer { window.close() }
        window.setContentSize(NSSize(width: 1500, height: 800))
        model.page = .terminal
        let bottom = { AX.frame("dock-bottom", in: window).map { $0.maxY - window.frame.minY - CGFloat(s.metrics.h24) } ?? -1 }
        try await s.until {
            abs(Scene.leading(in: window) - 260 * CGFloat(s.metrics.scale)) < 1 && abs(bottom() - CGFloat(s.metrics.h32)) < 1
        }
        withExtendedLifetime(rebuilt) {}
    }

    @Test func draggingATabAcrossTheTerminalMovesThePanel() async throws {
        let s = try await Scene.make(page: .terminal, terminal: true)
        defer { s.close() }
        let terminal = try #require(s.terminal())
        let across = terminal.convert(NSPoint(x: terminal.bounds.midX, y: terminal.bounds.midY), to: nil)
        let trailing = s.point(try await s.element("dock-trailing"))
        let bottom = s.point(try await s.element("dock-bottom"))
        s.drag(from: s.point(try await s.element("dock-tab-sample-trailing")), through: [across, trailing], release: bottom)
        try await s.until {
            s.inside("dock-tab-sample-trailing", "dock-bottom") && !s.inside("dock-tab-sample-trailing", "dock-trailing")
                && s.inside("dock-tab-monitor", "dock-trailing")
        }
        #expect(s.state.dockDrag == nil)

        let before = s.saves
        let leading = s.point(try await s.element("dock-leading"))
        let started = Box(false)
        withObservationTracking { _ = s.state.dockDrag } onChange: { MainActor.assumeIsolated { started.value = true } }
        s.drag(from: s.point(try await s.element("dock-tab-sample-trailing")), through: [across, leading], release: across)
        try await s.until { started.value && s.state.dockDrag == nil }
        #expect(s.commandB())
        try await s.until { s.settings.layouts["terminal"]?.leading.collapsed == true }
        #expect(s.saves == before + 1)
        #expect(s.inside("dock-tab-sample-trailing", "dock-bottom"))
    }

    @Test func maximizeKeepsTheSameTerminal() async throws {
        let s = try await Scene.make(page: .terminal, terminal: true)
        defer { s.close() }
        let terminal = try #require(s.terminal())
        AX.press(try await s.element("dock-bottom-maximize"))
        try await s.until { terminal.window == nil && s.terminal() == nil }
        AX.press(try await s.element("dock-bottom-maximize"))
        try await s.until { s.terminal() === terminal && s.window.firstResponder === terminal }
    }

    @Test func theTerminalKeepsFocusAcrossAToggle() async throws {
        let s = try await Scene.make(page: .terminal, terminal: true)
        defer { s.close() }
        let terminal = try #require(s.terminal())
        let (row, tall) = (CGFloat(s.metrics.h32), CGFloat(s.metrics.bottomHeight))
        #expect(s.commandJ())
        try await s.until { abs(s.bottom - row) < 1 }
        #expect(s.window.firstResponder === terminal)
        #expect(s.commandJ())
        try await s.until { abs(s.bottom - tall) < 1 }
        #expect(s.window.firstResponder === terminal)
    }

    @Test func aGroupRenameSurvivesCollapsingTheSidebar() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.contextMenu(try await s.element("sidebar-group-\(Fixture.Showcase.production)"), choose: L("ui-group-rename"))
        try await s.until { s.field("sidebar-group-name").map { $0.currentEditor() != nil && s.window.firstResponder === $0.currentEditor() } == true }
        s.type("123")
        try await s.until { s.field("sidebar-group-name")?.stringValue.hasSuffix("123") == true }
        let draft = try #require(s.field("sidebar-group-name")).stringValue
        #expect(s.commandB())
        try await s.until { s.sidebarHidden && s.field("sidebar-group-name") == nil }
        #expect(s.commandB())
        try await s.until { s.field("sidebar-group-name")?.stringValue == draft }
    }

    @Test func aGroupNameDraftSurvivesAVisitToTheTerminal() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        AX.press(try await s.element("sidebar-group-new"))
        try await s.until { s.field("sidebar-group-name").map { s.window.firstResponder === $0.currentEditor() } == true }
        s.type("12")
        try await s.until { s.field("sidebar-group-name")?.stringValue == "12" }
        s.fixture.model.page = .terminal
        try await s.until { AX.find("sidebar-host-new", in: s.window) != nil && s.field("sidebar-group-name") == nil }
        s.fixture.model.page = .overview
        try await s.until { s.field("sidebar-group-name")?.stringValue == "12" }
    }

    @Test func theForwardDetailFollowsItsDock() async throws {
        let s = try await Scene.make(page: .forwards)
        defer { s.close() }
        let row = Fixture.Showcase.forwards[0]
        try await s.until { !s.stores.forwards.snapshot.loading }
        #expect(AX.find("forward-detail-edit", in: s.window) == nil)
        s.stores.forwards.selection = row
        _ = try await s.element("forward-detail-edit")
        #expect(s.inside("forward-detail-edit", "dock-trailing"))
        #expect(s.optionCommandB())
        try await s.until { AX.find("forward-detail-edit", in: s.window) == nil && AX.find("dock-trailing", in: s.window) == nil }
        #expect(s.stores.forwards.selection == row)
        AX.press(try await s.element("layout-toggle-trailing"))
        try await s.until { s.inside("forward-detail-edit", "dock-trailing") }
        #expect(s.stores.forwards.selection == row)
    }

    @Test func editingFromAMaximizedDetailStillOpensTheDialog() async throws {
        let s = try await Scene.make(page: .forwards)
        defer { s.close() }
        try await s.until { !s.stores.forwards.snapshot.loading }
        s.stores.forwards.selection = Fixture.Showcase.forwards[0]
        #expect(AX.perform(L("ui-dock-move-bottom"), on: try await s.element("dock-trailing-collapse")))
        try await s.until { s.inside("forward-detail-edit", "dock-bottom") }
        AX.press(try await s.element("dock-bottom-maximize"))
        try await s.until { AX.find("forwards-table", in: s.window) == nil && s.inside("forward-detail-edit", "dock-bottom") }
        AX.press(try await s.element("forward-detail-edit"))
        try await s.until { s.window.attachedSheet != nil && s.stores.forwards.editing != nil }
        let sheet = try #require(s.window.attachedSheet)
        let escape = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: sheet.windowNumber, context: nil,
            characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53
        )!
        if !sheet.performKeyEquivalent(with: escape) { sheet.sendEvent(escape) }
        try await s.until { s.window.attachedSheet == nil && s.stores.forwards.editing == nil }
    }
}
