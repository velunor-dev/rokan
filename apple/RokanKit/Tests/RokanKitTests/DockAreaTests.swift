// Offscreen dock tests cover layout, resizing and panel moves. Wait for the measured pass after the initial
// zero-size layout and allow for SwiftUI's pixel rounding. Synthetic clicks here do not reach SwiftUI's
// tab gesture. DockHostTests drives the drag across AppKit views.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private final class Recorder {
    var sizes: [CGSize] = []
    var frames: [CGRect] = []
    var pace = Pace()
}

private final class MarkerView: NSView {
    var recorder: Recorder?
    override var acceptsFirstResponder: Bool { true }

    override func setFrameSize(_ size: NSSize) {
        if size != frame.size { recorder?.sizes.append(size) }
        super.setFrameSize(size)
    }

    func sample() {
        guard let recorder, window != nil else { return }
        recorder.pace.tick()
        let frame = convert(bounds, to: nil)
        if recorder.frames.last != frame { recorder.frames.append(frame) }
    }
}

private struct Marker: NSViewRepresentable {
    let id: String
    var recorder: Recorder?

    func makeNSView(context: Context) -> MarkerView { MarkerView() }

    func updateNSView(_ view: MarkerView, context: Context) {
        view.identifier = NSUserInterfaceItemIdentifier(id)
        view.recorder = recorder
    }
}

private struct OwnHeader: View {
    let id: String
    @Environment(\.dockControls) private var controls

    var body: some View {
        Marker(id: id).overlay(alignment: .topTrailing) { controls }
    }
}

@MainActor @Observable private final class Selection {
    var on = false
}

private struct Detail: View {
    let selection: Selection

    var body: some View {
        if selection.on {
            VStack(spacing: 0) {
                Color(nsColor: .red)
                Color(nsColor: .blue)
            }
        }
    }
}

@MainActor private struct Scene: HostedScene {
    nonisolated static let page = "terminal"
    static let centerMin = CGSize(width: 360, height: 200)

    let fixture: Fixture
    let window: WindowState
    let hosting: NSHostingView<AnyView>
    let frame: NSWindow

    static func make(
        panels: [String] = ["a", "b", "c"], accessory: CGFloat? = nil, stored: (@MainActor (inout PageLayout) -> Void)? = nil
    ) async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.showcase)
        if let stored {
            var layout = settled(stored: nil, panels: [])
            stored(&layout)
            try await fixture.model.settings.editLayout(page: page, panels: [], edit: .replace(layout: layout)).get()
        }
        let window = WindowState()
        let hosting = NSHostingView(rootView: root(panels, settings: fixture.model.settings, window: window, accessory: accessory))
        let frame = hosting.testWindow(width: 1200, height: 800)
        let scene = Scene(fixture: fixture, window: window, hosting: hosting, frame: frame)
        let measured = scene.model(panels).autoCollapsed(area: scene.size, centerMin: centerMin)
        try await scene.until { window.dockAuto[page] == measured }
        return scene
    }

    static func model(
        _ panels: [String], page: String = Scene.page, settings: SettingsStore, window: WindowState, accessory: CGFloat? = nil
    ) -> DockModel {
        let docks: [String: Dock] = ["a": .leading, "b": .bottom, "c": .trailing, "h": .bottom]
        let catalogue = panels.map { id in
            var extra: (@MainActor () -> AnyView)?
            if id == "b", let width = accessory {
                extra = { AnyView(Marker(id: "marker-b-accessory").frame(width: width, height: 10)) }
            }
            return Panel(
                id: id, title: id, icon: .selection, dock: docks[id]!, header: id == "h", accessory: extra
            ) {
                AnyView(OwnHeader(id: "marker-\(id)"))
            }
        }
        return DockModel(page: page, panels: catalogue, settings: settings, window: window)
    }

    static func root(
        _ panels: [String], page: String = Scene.page, settings: SettingsStore, window: WindowState, accessory: CGFloat? = nil
    ) -> AnyView {
        let model = model(panels, page: page, settings: settings, window: window, accessory: accessory)
        return AnyView(
            DockArea(model: model, centerMin: centerMin) { Marker(id: "marker-centre") }
                .environment(settings).environment(window).environment(\._accessibilityReduceMotion, false)
        )
    }

    var settings: SettingsStore { fixture.model.settings }
    var metrics: Metrics { settings.theme.metrics }
    var line: CGFloat { CGFloat(metrics.separator) / frame.backingScaleFactor }
    var leading: CGFloat { CGFloat(metrics.sidebarWidth) }
    var trailing: CGFloat { CGFloat(metrics.detailWidth) }
    var size: CGSize { hosting.bounds.size }

    var stored: PageLayout? { settings.layouts[Self.page] }

    func model(_ panels: [String] = ["a", "b", "c"]) -> DockModel {
        var model = Self.model(panels, settings: settings, window: window)
        model.displayScale = frame.backingScaleFactor
        return model
    }

    func record(_ recorder: Recorder, panels: [String] = ["a", "b", "c"], page: String = Scene.page, reduceMotion: Bool = false) {
        let model = Self.model(panels, page: page, settings: settings, window: window)
        hosting.rootView = AnyView(
            DockArea(model: model, centerMin: Self.centerMin) { Marker(id: "marker-centre", recorder: recorder) }
                .transformEnvironment(\._accessibilityReduceMotion) { $0 = reduceMotion }
                .environment(settings).environment(window)
        )
    }

    func swap(_ panels: [String], page: String = Scene.page, accessory: CGFloat? = nil) {
        hosting.rootView = Self.root(panels, page: page, settings: settings, window: window, accessory: accessory)
    }

    func until(at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool) async throws {
        try await fixture.waitUntil(laying: hosting, at: at) {
            (marker("centre") as? MarkerView)?.sample()
            return condition()
        }
    }

    var views: [NSView] { hosting.testDescendants }

    func marker(_ id: String) -> NSView? { views.first { $0.identifier?.rawValue == "marker-\(id)" } }

    func frame(_ id: String) -> CGRect? { marker(id).map(frame(of:)) }

    func frame(of view: NSView) -> CGRect {
        let rect = view.convert(view.bounds, to: nil)
        return CGRect(x: rect.minX, y: size.height - rect.maxY, width: rect.width, height: rect.height)
    }

    var splitters: [SplitterView] { views.compactMap { $0 as? SplitterView } }

    func splitter(_ dock: String) -> SplitterView? {
        splitters.first { $0.accessibilityIdentifier() == "dock-splitter-\(dock)" }
    }

    func mouse(_ type: NSEvent.EventType, on splitter: SplitterView, dx: CGFloat, clicks: Int = 1) -> NSEvent {
        let start = splitter.convert(NSPoint(x: splitter.bounds.midX, y: splitter.bounds.midY), to: nil)
        return NSEvent.mouseEvent(
            with: type, location: NSPoint(x: start.x + dx, y: start.y), modifierFlags: [], timestamp: 0,
            windowNumber: frame.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1
        )!
    }

    func resize(_ width: CGFloat) { frame.setContentSize(NSSize(width: width, height: 800)) }

    func close() { fixture.close(frame) }
}

private let snap: CGFloat = 0.3

@MainActor struct DockAreaTests {
    @Test func bottomSplitterTracksTheBoundaryAboveTheBatchBar() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let footer = AnyView(Spacer().frame(height: CGFloat(s.metrics.h40)))
        s.hosting.rootView = AnyView(DockArea(model: s.model(), centerMin: Scene.centerMin, footer: footer) {
            Marker(id: "marker-centre")
        }.environment(s.settings).environment(s.window))
        try await s.until {
            guard let splitter = s.splitter("bottom"), let centre = s.frame("centre") else { return false }
            return abs(s.frame(of: splitter).midY - centre.maxY - s.line / 2) <= s.line / 2
        }
    }

    @Test(arguments: ["leading", "trailing", "bottom"])
    func theHoverLineStaysThroughADrag(dock: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.splitter(dock) != nil }
        let splitter = try #require(s.splitter(dock))
        let accent = CGFloat(s.metrics.accentLine)
        #expect(splitter.line == nil)
        splitter.mouseEntered(with: NSEvent())
        let line = try #require(splitter.line)
        let bounds = splitter.bounds
        #expect(bounds.contains(line))
        #expect(line.size == (dock == "bottom" ? CGSize(width: bounds.width, height: accent) : CGSize(width: accent, height: bounds.height)))
        #expect(CGPoint(x: line.midX, y: line.midY) == CGPoint(x: bounds.midX, y: bounds.midY))
        splitter.mouseExited(with: NSEvent())
        #expect(splitter.line == nil)

        splitter.mouseEntered(with: NSEvent())
        splitter.mouseDown(with: s.mouse(.leftMouseDown, on: splitter, dx: 0))
        splitter.mouseExited(with: NSEvent())
        #expect(splitter.line != nil)
        splitter.mouseUp(with: s.mouse(.leftMouseUp, on: splitter, dx: 2000))
        #expect(splitter.line == nil)
    }

    @Test(arguments: [(40, false), (40, true), (2000, false)])
    func splitterCommitsWithinLimitsOnOriginalPage(distance: Int, switchPage: Bool) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.splitter("leading") != nil }
        let splitter = try #require(s.splitter("leading"))
        let up = s.mouse(.leftMouseUp, on: splitter, dx: CGFloat(distance))
        splitter.mouseDown(with: s.mouse(.leftMouseDown, on: splitter, dx: 0))
        splitter.mouseDragged(with: s.mouse(.leftMouseDragged, on: splitter, dx: CGFloat(distance)))
        if distance == 2000 {
            splitter.mouseUp(with: up)
            try await s.until {
                let width = s.frame("centre")?.width ?? 0
                return width > Scene.centerMin.width - snap && width < Scene.centerMin.width + 2 * CGFloat(s.metrics.scale)
            }
            return
        }
        try await s.until { abs((s.frame("a")?.width ?? 0) - (s.leading + 40)) < snap }
        #expect(s.stored == nil)
        if switchPage {
            s.swap(["a", "b", "c"], page: "overview")
            try await s.until { s.window.dockAuto["overview"] != nil }
            #expect(abs((s.frame("a")?.width ?? 0) - s.leading) < snap)
            splitter.mouseDragged(with: s.mouse(.leftMouseDragged, on: splitter, dx: 40))
        }
        splitter.mouseUp(with: up)
        let expected = UInt32(((s.leading + 40) / CGFloat(s.metrics.scale)).rounded(.down))
        try await s.until { s.stored?.leading.size == expected }
        #expect(s.settings.layout(page: "overview") == nil)
    }

    @Test func detailSnapsToColumnsAndResetsOnDoubleClick() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.resize(s.leading + Scene.centerMin.width + s.trailing)
        try await s.until { s.frame("centre")?.width == Scene.centerMin.width && s.splitter("trailing") != nil }
        let handle = try #require(s.splitter("trailing"))
        handle.mouseDown(with: s.mouse(.leftMouseDown, on: handle, dx: 0))
        handle.mouseDragged(with: s.mouse(.leftMouseDragged, on: handle, dx: -43))
        try await s.until { s.frame("c")?.width == 352 && s.marker("a") == nil }
        handle.mouseUp(with: s.mouse(.leftMouseUp, on: handle, dx: 0))
        try await s.until { s.stored?.trailing.size == 352 && s.marker("a") == nil && s.frame("c")?.width == 352 }
        handle.mouseDown(with: s.mouse(.leftMouseDown, on: handle, dx: 0, clicks: 2))
        try await s.until { s.stored?.trailing.size == nil && s.frame("c")?.width == s.trailing && s.marker("a") != nil }
    }

    @Test(arguments: [(Dock.leading, "a", "leading"), (.bottom, "b", "bottom"), (.trailing, "c", "trailing")])
    func collapsedDocksKeepTheirControlsButHidePanelAndSplitter(dock: Dock, panel: String, edge: String) async throws {
        let s = try await Scene.make(stored: { $0[dock].collapsed = true })
        defer { s.close() }
        try await s.until { s.marker("centre") != nil && s.window.liveDocks[Scene.page]?.contains(dock) == true }
        #expect(s.marker(panel) == nil && s.splitter(edge) == nil)
    }

    @Test(arguments: [false, true]) func ownHeaderExposesDockActions(move: Bool) async throws {
        let s = try await Scene.make(panels: ["a", "h", "c"])
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        try await s.until { s.marker("h") != nil && AX.find("dock-bottom-collapse", in: s.frame) != nil }
        #expect(AX.find("dock-tab-h", in: s.frame) == nil)
        if move {
            let collapse = try #require(AX.find("dock-bottom-collapse", in: s.frame))
            #expect(AX.perform(L("ui-dock-move-trailing"), on: collapse))
            try await s.until { s.stored?.trailing.panels.contains("h") == true && AX.find("dock-tab-h", in: s.frame) != nil }
            return
        }
        let maximize = try #require(AX.find("dock-bottom-maximize", in: s.frame))
        AX.press(maximize)
        try await s.until { s.window.maximized.contains(Scene.page) && s.marker("centre") == nil }
        AX.press(try #require(AX.find("dock-bottom-collapse", in: s.frame)))
        try await s.until { s.stored?.bottom.collapsed == true && AX.find("dock-tab-h", in: s.frame) != nil }
        #expect(s.marker("h") == nil)

        let panels = ["a", "b", "h", "c"]
        s.swap(panels)
        try await s.settings.editLayout(page: Scene.page, panels: [], edit: .replace(layout: settled(stored: nil, panels: []))).get()
        try await s.until { AX.find("dock-tab-h", in: s.frame) != nil && AX.find("dock-tab-b", in: s.frame) != nil && s.marker("b") != nil }

        var model = s.model(panels)
        s.hosting.rootView = AnyView(s.hosting.rootView.onPreferenceChange(DockTabFrames.self) { model.tabFrames = $0 })
        try await s.until { model.tabFrames.count == panels.count }
        let second = try #require(model.tabFrames["h"])
        let drag = DockDrag(page: Scene.page, panel: "b", location: CGPoint(x: second.midX, y: second.midY))
        await model.drop(drag, in: s.size, centerMin: Scene.centerMin, auto: [])
        try await s.until { s.stored?.bottom.panels == ["h", "b"] }
        let tab = try #require(AX.find("dock-tab-b", in: s.frame))
        #expect(AX.perform(L("ui-move-left"), on: tab))
        try await s.until { s.stored?.bottom.panels == ["b", "h"] }
        #expect(s.stored?.bottom.active == "b", "Moving the tab back preserves selection")
    }

    @Test(arguments: [200, 900] as [CGFloat]) func accessoryDoesNotOverlapPanel(width: CGFloat) async throws {
        let s = try await Scene.make(accessory: width)
        defer { s.close() }
        try await s.until { s.marker("b-accessory") != nil && s.marker("b") != nil }
        let toolbar = try #require(s.frame("b-accessory"))
        let panel = try #require(s.frame("b"))
        #expect(toolbar.maxY <= panel.minY + snap)
    }

    @Test func reopeningAStoredCollapseWinsOverTheOtherSide() async throws {
        let s = try await Scene.make(stored: { $0.trailing.collapsed = true })
        defer { s.close() }
        s.resize(s.leading + Scene.centerMin.width + s.trailing - 1)
        try await s.until { s.frame("centre")?.width == Scene.centerMin.width + s.trailing - 1 }
        await s.model().toggle(.trailing)
        try await s.until { s.marker("c") != nil && s.marker("a") == nil }
        s.resize(1200)
        try await s.until { s.marker("c") != nil && s.marker("a") != nil }
        s.resize(s.leading + Scene.centerMin.width + s.trailing - 1)
        try await s.until { s.marker("c") == nil && s.marker("a") != nil }
    }

    @Test func aShrinkingAreaGivesWayAndComesBack() async throws {
        let s = try await Scene.make(panels: ["a", "b"])
        defer { s.close() }
        let width = s.leading + Scene.centerMin.width + s.trailing - 1
        s.resize(width)
        try await s.until { s.window.dockAuto[Scene.page] == [] && s.marker("a") != nil }
        s.swap(["a", "b", "c"])
        try await s.until { s.window.dockAuto[Scene.page] == [.trailing] }
        let full = s.leading + Scene.centerMin.width + s.trailing
        let strip = s.leading + Scene.centerMin.width
        let stages: [(width: CGFloat, auto: Set<Dock>)] = [
            (1200, []), (full - 1, [.trailing]), (strip - 1, [.trailing, .leading]), (full - 1, [.trailing]), (1200, []),
        ]
        for stage in stages {
            s.resize(stage.width)
            try await s.until { s.window.dockAuto[Scene.page] == stage.auto && s.marker("centre") != nil }
            let sidebarHidden = stage.auto.contains(.leading)
            let hidden = stage.auto.contains(.trailing)
            #expect((s.marker("c") == nil) == hidden && (s.marker("a") == nil) == sidebarHidden)
            #expect(s.stored == nil)
        }
    }

    @Test func maximizeEndsWhenTheBottomDockEmpties() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.window.maximized.insert(Scene.page)
        try await s.until { s.marker("b") != nil && s.marker("centre") == nil }
        s.swap(["a", "c"])
        try await s.until { s.marker("centre") != nil && !s.window.maximized.contains(Scene.page) }
        #expect(s.marker("b") == nil)
    }

    @Test(arguments: [false, true]) func invalidatedDragEnds(changePage: Bool) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.window.dockDrag = DockDrag(page: Scene.page, panel: "a", location: .zero)
        if changePage {
            s.swap(["a", "b", "c"], page: "overview")
        } else {
            s.swap(["a", "b"])
            try await s.until { s.window.liveDocks[Scene.page] == [.leading, .bottom] }
            #expect(s.window.dockDrag?.panel == "a")
            s.window.dockDrag = DockDrag(page: Scene.page, panel: "b", location: .zero)
            s.swap(["a"])
        }
        try await s.until { s.window.dockDrag == nil }
        #expect(s.settings.layout(page: "overview") == nil && s.stored == nil)
    }

    @Test(arguments: [(Dock.leading, "a"), (.bottom, "b"), (.trailing, "c")])
    func aToggledPanelSlidesWhileTheTerminalResizesOnce(dock: Dock, panel: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let centre = Recorder()
        s.record(centre)
        try await s.until { centre.sizes.count > 0 && s.marker(panel) != nil }
        let (open, wide) = (try #require(s.frame(panel)), centre.sizes.last!)
        (centre.sizes, centre.pace) = ([], Pace())

        s.model().toggleFromControl(dock)
        try await s.until { s.marker(panel) == nil && s.window.pendingDocks[Scene.page]?[dock] == nil }
        let closing = centre.frames
        #expect(centre.sizes.count == 1, "\(centre.sizes)")
        let narrow = try #require(centre.sizes.last)
        #expect(narrow.width > wide.width || narrow.height > wide.height)
        if dock == .leading {
            #expect(centre.pace.stalled || closing.contains { $0.minX > 1 && $0.minX < open.width - 1 }, "\(closing)")
        }
        #expect(s.splitter("\(dock)") == nil)

        (centre.sizes, centre.frames) = ([], [])
        s.model().toggleFromControl(dock)
        try await s.until { s.marker(panel) != nil }
        #expect(s.frame(panel)?.size == open.size, "The panel is laid out at its final size from the start")
        #expect(s.splitter("\(dock)") == nil)
        try await s.until { centre.sizes.count > 0 && s.splitter("\(dock)") != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(centre.sizes == [wide])
        #expect(s.frame(panel) == open)
    }

    @Test func aSecondToggleTurnsTheSlideBack() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let centre = Recorder()
        s.record(centre)
        try await s.until { centre.sizes.count > 0 && s.marker("a") != nil }
        let open = try #require(s.frame("a"))
        (centre.sizes, centre.frames, centre.pace) = ([], [], Pace())
        s.model().toggleFromControl(.leading)
        try await s.until { centre.frames.contains { $0.minX < open.width * 0.7 } }
        let turn = centre.frames.count
        s.model().toggleFromControl(.leading)
        try await s.until { s.splitter("leading") != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(s.frame("a") == open)
        #expect(centre.pace.stalled || centre.sizes.count == 2, "Once wider, once back: \(centre.sizes)")
        let steps = centre.frames.map(\.minX)
        #expect(centre.pace.stalled || (steps.allSatisfy { $0 > 0 } && steps[turn] < open.width - 1), "\(steps)")
    }

    @Test func maximizingAndRestoringResizeTheTerminalOnlyBehindThePanel() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let centre = Recorder()
        s.record(centre)
        try await s.until { centre.sizes.count > 0 && s.marker("b") != nil }
        let (open, rest) = (try #require(s.frame("b")), centre.sizes.last!)
        centre.sizes = []
        s.model().toggleMaximized()
        try await s.until { s.marker("b") != nil && s.frame("b")!.height > open.height && s.marker("centre") != nil }
        try await s.until { s.marker("centre") == nil }
        #expect(centre.sizes.isEmpty)
        #expect(abs((s.frame("b")?.maxY ?? 0) - s.size.height) < snap)
        s.model().toggleMaximized()
        try await s.until { s.splitter("bottom") != nil }
        #expect(s.frame("b") == open)
        #expect(Set(centre.sizes.filter { $0 != .zero }.map(\.height)) == [rest.height])
    }

    @Test(arguments: ["resize", "page", "reduced", "background", "drag"])
    func onlyAUserToggleSlides(cause: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let centre = Recorder()
        s.record(centre, reduceMotion: cause == "reduced")
        try await s.until { centre.sizes.count > 0 && s.marker("a") != nil && s.splitter("trailing") != nil }
        (centre.sizes, centre.frames) = ([], [])
        switch cause {
        case "resize":
            s.resize(s.leading + Scene.centerMin.width - 1)
        case "page":
            var layout = settled(stored: nil, panels: [])
            layout.leading.collapsed = true
            try await s.settings.editLayout(page: "overview", panels: [], edit: .replace(layout: layout)).get()
            s.record(centre, page: "overview")
        case "drag":
            s.resize(s.leading + Scene.centerMin.width + s.trailing)
            try await s.until { s.frame("centre")?.width == Scene.centerMin.width }
            centre.frames = []
            let handle = try #require(s.splitter("trailing"))
            handle.mouseDown(with: s.mouse(.leftMouseDown, on: handle, dx: 0))
            handle.mouseDragged(with: s.mouse(.leftMouseDragged, on: handle, dx: -43))
        default:
            if cause == "background" { s.window.watchMotion(of: s.frame) }
            s.model().toggleFromControl(.leading)
        }
        try await s.until { s.marker("a") == nil && s.marker("centre") != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(centre.frames.allSatisfy { $0.minX == 0 || abs($0.minX - s.leading) < snap }, "\(centre.frames)")
    }

    @Test(arguments: [(Scene.page, false), ("overview", false), ("overview", true)])
    func aSelectionSlidesTheDetailInAndOut(page: String, reduceMotion: Bool) async throws {
        let s = try await Scene.make(panels: ["a", "b"])
        defer { s.close() }
        let centre = Recorder()
        s.record(centre, panels: ["a", "b"], page: page, reduceMotion: reduceMotion)
        try await s.until { centre.sizes.count > 0 && s.window.liveDocks[page] == [.leading, .bottom] }
        try await Task.sleep(for: .milliseconds(100))
        for shown in [true, false] {
            (centre.sizes, centre.frames, centre.pace) = ([], [], Pace())
            s.record(centre, panels: shown ? ["a", "b", "c"] : ["a", "b"], page: page, reduceMotion: reduceMotion)
            var beside = false
            try await s.until {
                if let panel = s.frame("c"), panel.minX > s.size.width - s.trailing + 1, panel.minX < s.size.width - 1 { beside = true }
                return shown ? s.splitter("trailing") != nil : s.marker("c") == nil
            }
            try await Task.sleep(for: .milliseconds(100))
            #expect(beside != reduceMotion || centre.pace.stalled, "shown: \(shown)")
            if page == Scene.page { #expect(centre.sizes.count == 1, "\(centre.sizes)") }
        }
        (centre.sizes, centre.frames) = ([], [])
        s.record(centre, panels: ["a", "b", "c"], page: "forwards", reduceMotion: reduceMotion)
        try await s.until { s.splitter("trailing") != nil }
        #expect(centre.frames.allSatisfy { abs($0.width - (s.size.width - s.leading - s.trailing)) < 2 }, "\(centre.frames)")
    }

    @Test func aNarrowSideKeepsTheTitleOfItsSelectedTab() async throws {
        func widths(_ size: UInt32) async throws -> [CGFloat] {
            let s = try await Scene.make(stored: { $0.trailing.size = size })
            defer { s.close() }
            let titles = ["monitor": "Monitoring", "system": "Operating system", "commands": "Quick commands"]
            let panels = titles.sorted { $0.key > $1.key }.map { id, title in
                Panel(id: id, title: title, icon: .selection, dock: .trailing) { AnyView(Marker(id: "marker-\(id)")) }
            }
            let model = DockModel(page: Scene.page, panels: panels, settings: s.settings, window: s.window)
            s.hosting.rootView = AnyView(DockArea(model: model, centerMin: Scene.centerMin) { Marker(id: "marker-centre") }
                .environment(s.settings).environment(s.window))
            try await s.until { panels.allSatisfy { AX.find("dock-tab-\($0.id)", in: s.frame) != nil } }
            let active = try #require(model.active(in: .trailing)?.id)
            let other = try #require(panels.first { $0.id != active }?.id)
            return [active, other].map { AX.frame("dock-tab-\($0)", in: s.frame)?.width ?? 0 }
        }
        let (wide, narrow) = (try await widths(600), try await widths(260))
        #expect(narrow[0] > wide[0] && narrow[1] < wide[1] / 2, "\(wide) \(narrow)")
    }

    @Test func aDetailLeavesWithWhatItShowed() async throws {
        let s = try await Scene.make(panels: ["a"])
        defer { s.close() }
        let selection = Selection()
        func show() {
            var panels = [Panel(id: "a", title: "a", icon: .selection, dock: .leading) { AnyView(Marker(id: "marker-a")) }]
            if selection.on { panels.append(Panel(id: "c", title: "c", icon: .selection, dock: .trailing, header: true) { AnyView(Detail(selection: selection)) }) }
            let model = DockModel(page: "overview", panels: panels, settings: s.settings, window: s.window)
            s.hosting.rootView = AnyView(DockArea(model: model, centerMin: Scene.centerMin) { Marker(id: "marker-centre") }
                .environment(s.settings).environment(s.window).environment(\._accessibilityReduceMotion, false))
        }
        show()
        try await s.until { s.marker("a") != nil }
        selection.on = true
        show()
        try await s.until { s.splitter("trailing") != nil }
        CATransaction.flush()
        try await Task.sleep(for: .milliseconds(100))
        selection.on = false
        show()
        s.hosting.layoutSubtreeIfNeeded()
        let picture = try #require(s.views.lazy.compactMap { $0.layer?.contents }.first { CFGetTypeID($0 as CFTypeRef) == CGImage.typeID }) as! CGImage
        let bitmap = NSBitmapImageRep(cgImage: picture)
        func color(_ part: CGFloat) -> NSColor? { bitmap.colorAt(x: bitmap.pixelsWide / 2, y: Int(CGFloat(bitmap.pixelsHigh) * part))?.usingColorSpace(.sRGB) }
        let (top, bottom) = (try #require(color(0.25)), try #require(color(0.75)))
        #expect(top.redComponent > 0.8 && top.blueComponent < 0.4, "\(top)")
        #expect(bottom.blueComponent > 0.8 && bottom.redComponent < 0.4, "\(bottom)")
    }

    @Test func aLeavingPanelGivesUpTheKeyboard() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.marker("a") != nil }
        let panel = try #require(s.marker("a") as? MarkerView)
        #expect(s.frame.makeFirstResponder(panel))
        s.model().toggleFromControl(.leading)
        try await s.until { s.frame.firstResponder !== panel }
        #expect(panel.window != nil, "The panel is still sliding out")
        let point = panel.convert(NSPoint(x: panel.bounds.maxX - 2, y: panel.bounds.midY), to: nil)
        #expect(s.hosting.hitTest(point) !== panel)
    }

    @Test(arguments: ["tab", "page", "open", "background"])
    func onlyAChangeOfTabFadesThePanelIn(cause: String) async throws {
        let s = try await Scene.make(panels: ["b", "h"])
        defer { s.close() }
        if cause == "background" { s.window.watchMotion(of: s.frame) }
        try await s.until { s.marker("b") != nil }
        let model = s.model(["b", "h"])
        var next = "h"
        switch cause {
        case "page":
            s.swap(["h"], page: "overview")
        case "open":
            next = "b"
            await model.toggle(.bottom)
            try await s.until { s.marker("b") == nil }
            await model.toggle(.bottom)
        default:
            await model.select("h")
        }
        let start = ContinuousClock.now
        var faded = false
        try await s.until {
            var layer = s.marker(next)?.layer
            while let current = layer {
                if current.opacity < 1 { faded = true }
                layer = current.superlayer
            }
            return s.marker(next) != nil && (next == "b" || s.marker("b") == nil) && start.duration(to: .now) > .milliseconds(400)
        }
        #expect(faded == (cause == "tab"))
    }
}
