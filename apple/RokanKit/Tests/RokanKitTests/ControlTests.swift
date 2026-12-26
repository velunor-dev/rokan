// Shared control tests use rendered pixels and accessibility to check appearance, input and feedback.
// SwiftUI clicks require an ordered window, so place it offscreen. With keyboard navigation off, button
// semantics are observable but keyboard focus is not. Idle antialiasing can match the spinner at the usual
// color tolerance. Simulate scroller preferences per view to avoid changing process-wide settings.
// Check exact spinner counts in a separate process because other suites subscribe to the same clock.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor final class ManualClock: RokanKit.Clock {
    private var now = Duration.zero
    private var sleepers: [(until: Duration, continuation: CheckedContinuation<Void, any Error>)] = []

    var waiting: Int { sleepers.count }

    func sleep(for duration: Duration) async throws {
        try await withCheckedThrowingContinuation { sleepers.append((now + duration, $0)) }
    }

    func advance(by duration: Duration) {
        now += duration
        let due = sleepers.filter { $0.until <= now }
        sleepers.removeAll { $0.until <= now }
        for sleeper in due { sleeper.continuation.resume() }
    }
}

@MainActor @Observable private final class Scene {
    var succeeded = 0
    var spinners = 5
    var reduceMotion = false
    var hovering = false
    var focused = false
    var error: String?
    var busy = false
    var showsSuccess = false
    var clicks = 0
    var mounted = true
    var segment = "a"
}

@MainActor private final class DropdownProbe {
    var picks: [String] = []
    var request: DropdownRequest?

    func record(_ request: DropdownRequest?) { self.request = request }
}

private extension View {
    func onWhite() -> some View { frame(maxWidth: .infinity, maxHeight: .infinity).background(.white) }
}

@MainActor final class ControlTests {
    @Test func dragLiftThresholdCancelAndDrop() {
        let frames = [0: CGRect(x: 0, y: 0, width: 100, height: 32),
                      1: CGRect(x: 0, y: 32, width: 100, height: 64),
                      2: CGRect(x: 0, y: 96, width: 100, height: 32)]
        var drag = DragLift()
        drag.update(0, delta: 3, frames: frames, threshold: 4)
        #expect(drag.source == nil)
        drag.update(0, delta: 4, frames: frames, threshold: 4)
        #expect(drag.source == 0)
        drag.update(0, delta: 60, frames: frames, threshold: 4)
        #expect(drag.target == 1)
        #expect(drag.shift(1) == -32)
        #expect(drag.shift(2) == 0)
        drag.cancel()
        drag.update(0, delta: 120, frames: frames, threshold: 4)
        #expect(drag.drop() == nil)
        var order = ["a", "b", "c"]
        drag.update(0, delta: 120, frames: frames, threshold: 4)
        if let (from, to) = drag.drop() {
            let item = order.remove(at: from)
            order.insert(item, at: to)
        }
        #expect(order == ["b", "c", "a"])
        #expect(drag.drop() == nil)
    }
    @Test func dragUsesCurrentSourceFrame() {
        var drag = DragLift()
        let frames = [0: CGRect(x: 0, y: 0, width: 100, height: 32),
                      1: CGRect(x: 0, y: 32, width: 100, height: 32)]
        drag.update(0, delta: 10, frames: frames, threshold: 4)
        drag.update(0, delta: 10, frames: frames.mapValues { $0.offsetBy(dx: 0, dy: -20) }, threshold: 4)
        #expect(drag.shift(0) == 30)
        #expect(drag.target == 1)
    }

    @Test func fixedMonitorSectionsFollowTheirAnchor() {
        let frames = Dictionary(uniqueKeysWithValues: (0..<5).map { ($0, CGRect(x: 0, y: CGFloat($0 * 32), width: 100, height: 32)) })
        var drag = DragLift()
        let order = DetailOrder(ids: ["cpu", "memory", "gpu", "disk", "containers"], roles: ["gpu": .attached, "containers": .fixed])
        let slots = order.slots(order.defaults)
        for index in [2, 4] {
            drag.update(index, delta: -68, frames: frames, threshold: 4, slots: slots)
            #expect(drag.source == nil)
        }
        #expect(slots.neighbour(1, step: 1) == 3)
        #expect(slots.neighbour(3, step: 1) == nil)
        drag.update(1, delta: 120, frames: frames, threshold: 4, slots: slots)
        #expect(drag.target == 3)
        #expect(drag.shift(3) == -64)
        #expect(drag.shift(2) == 32)
        #expect(drag.shift(4) == 0)
        #expect(drag.drop()?.1 == 3)
        drag.update(3, delta: -55, frames: frames, threshold: 4, slots: slots)
        #expect(drag.target == 1)
        #expect(drag.shift(1) == 32)
        #expect(drag.shift(2) == 32)
    }

    @Test(arguments: [
        (["cpu", "network", "disk"], 2, -60, 1, [0, 32, 32, -64, 0]),
        (["cpu", "network", "disk"], 0, 60, 1, [64, -32, -32, 0, 0]),
        (["cpu", "network", "disk"], 1, 40, 2, [0, 32, 32, -64, 0]),
        (["cpu", "disk"], 1, -40, 0, [32, -32, 0, 0]),
    ] as [([String], Int, CGFloat, Int, [CGFloat])])
    func theSectionOfTheTargetsStaysBehindTheNetwork(widgets: [String], from: Int, delta: CGFloat, to: Int, shifts: [CGFloat]) {
        let sections = monitorSections(items: widgets.map { MonitorWidget(id: $0, style: .line) }).filter { $0.id != "gpu" }
        let slots = DetailOrder(ids: [], roles: LiveMonitor.roles(sections)).slots(sections)
        let frames = Dictionary(uniqueKeysWithValues: sections.indices.map { ($0, CGRect(x: 0, y: CGFloat($0 * 32), width: 100, height: 32)) })
        let index = { (id: String) in sections.firstIndex { $0.id == id }! }
        var drag = DragLift()
        drag.update(index("targets"), delta: delta, frames: frames, threshold: 4, slots: slots)
        #expect(drag.source == nil)
        drag.update(index(widgets[from]), delta: delta, frames: frames, threshold: 4, slots: slots)
        #expect(drag.target == index(widgets[to]))
        #expect(sections.indices.map { $0 == drag.source ? drag.slot : drag.shift($0) } == shifts)
    }

    private let fixture: Fixture

    init() async throws { fixture = try await Fixture.make(Fixture.populated) }
    isolated deinit { fixture.model.shutdown() }

    private struct Observed<Content: View>: View {
        @ViewBuilder let content: () -> Content
        var body: some View { content() }
    }

    @MainActor private struct Hosted: HostedScene {
        let fixture: Fixture
        let window: NSWindow
        let hosting: NSView

        init(_ view: some View, fixture: Fixture) {
            let hosting = NSHostingView(rootView: view.environment(fixture.model.settings).environment(WindowState()))
            self.fixture = fixture
            self.hosting = hosting
            window = hosting.testWindow(width: 240, height: 80)
        }

        func shows(_ color: NSColor) -> Bool { pixels(color) > 0 }

        func pixels(_ color: NSColor, tolerance: Int = 3) -> Int {
            hosting.layoutSubtreeIfNeeded()
            let bitmap = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds)!
            hosting.cacheDisplay(in: hosting.bounds, to: bitmap)
            let target = color.usingColorSpace(bitmap.colorSpace)!
            let channels = (0..<3).map { Int(([target.redComponent, target.greenComponent, target.blueComponent][$0] * 255).rounded()) }
            let data = bitmap.bitmapData!
            var count = 0
            for row in 0..<bitmap.pixelsHigh {
                for column in 0..<bitmap.pixelsWide {
                    let pixel = data + row * bitmap.bytesPerRow + column * bitmap.bitsPerPixel / 8
                    if (0..<3).allSatisfy({ abs(Int(pixel[$0]) - channels[$0]) <= tolerance }) { count += 1 }
                }
            }
            return count
        }

        func close() {
            window.contentView = nil
            window.close()
        }

        func click() {
            window.styleMask = .borderless
            window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
            window.orderFrontRegardless()
            hosting.layoutSubtreeIfNeeded()
            let point = hosting.convert(NSPoint(x: hosting.bounds.midX, y: hosting.bounds.midY), to: nil)
            let event = { (type: NSEvent.EventType) in
                NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1
                )!
            }
            window.sendEvent(event(.leftMouseDown))
            window.sendEvent(event(.leftMouseUp))
        }
    }

    @Test func theWidgetEditorColoursTheSparklineHeadingByItsLevel() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        try await fixture.model.settings.setMonitorWidgets([MonitorWidget(id: "cpu", style: .line)])
        let alert = fixture.model.settings.theme.nsColor(.statusAlert)
        for level in [MonitorLevel.normal, .alert] {
            var hot = host("c", seq: 1, cpu: 950)
            (hot.text.cpu, hot.usage.cpuReadingLevel) = ("95%", level)
            let editor = WidgetEditor(live: try live(hot)).environment(fixture.model).environment(MonitorRig().store)
                .environment(stores.processes).environment(stores.forwards)
                .frame(height: 72, alignment: .top).clipped()
            let hosted = Hosted(editor, fixture: fixture)
            defer { hosted.close() }
            hosted.commitFrame()
            #expect(hosted.shows(alert) == (level == .alert))
        }
    }

    @Test func groupHintSharesTitleBaseline() throws {
        let hosted = Hosted(SettingsGroup(titleID: "ui-nav-settings", hint: L("ui-nav-settings")) { EmptyView() }, fixture: fixture)
        defer { hosted.close() }
        hosted.commitFrame()
        let view = hosted.hosting
        let image = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: image)
        let w = image.pixelsWide
        let h = image.pixelsHigh
        let background = try #require(image.colorAt(x: w / 2, y: h / 2))
        func bottom(_ columns: Range<Int>) -> Int? {
            (h / 2..<h * 2 / 3).last { y in
                columns.contains { image.colorAt(x: $0, y: y) != background }
            }
        }
        let title = try #require(bottom(w / 16..<w / 2))
        let hint = try #require(bottom(w / 2..<w * 15 / 16))
        #expect(abs(title - hint) <= 1)
    }

    @Test func shotsWaitForRowActions() async throws {
        let scene = Scene()
        let hosted = Hosted(Observed { Color(nsColor: .red).frame(width: 30, height: 20).rowActions(scene.hovering) }, fixture: fixture)
        defer { hosted.close() }
        hosted.commitFrame()
        ShotMotion.active = true
        defer { ShotMotion.active = false }
        for visible in [true, false] {
            scene.hovering = visible
            hosted.commitFrame()
            #expect(ShotMotion.pending > 0)
            try await hosted.until { ShotMotion.pending == 0 }
            #expect(hosted.shows(.red) == visible)
        }
    }

    private struct HoverButton: View {
        let scene: Scene
        let policy: MotionPolicy
        @Environment(SettingsStore.self) private var settings
        @FocusState private var focused: Bool

        var body: some View {
            let motion = Motion(tokens: settings.theme.motion, policy: policy, reduceMotion: scene.reduceMotion)
            Button {} label: {
                Image(icon: .bell).glyph(16)
                    .hoverAct(.bell, size: 16, color: .icon, hovering: scene.hovering, motion: motion)
            }
            .focusable(interactions: .edit)
            .focused($focused)
            .onAppear { focused = true }
            .onChange(of: focused) { scene.focused = focused }
        }
    }

    @Test(arguments: [(MotionPolicy.focused, false), (.unfocused, false), (.hidden, false), (.focused, true)])
    func iconPlaysOncePerCompletedHover(policy: MotionPolicy, reduced: Bool) async throws {
        let scene = Scene()
        scene.reduceMotion = reduced
        let hosted = Hosted(HoverButton(scene: scene, policy: policy), fixture: fixture)
        defer { hosted.close() }
        func canvas() -> IconLayers.Canvas? {
            hosted.commitFrame()
            return hosted.hosting.testDescendants.compactMap { $0 as? IconLayers.Canvas }.first
        }
        try await hosted.until { scene.focused }
        #expect(canvas() == nil)
        scene.hovering = true
        guard policy == .focused && !reduced else {
            #expect(canvas() == nil)
            return
        }
        let first = try #require(canvas())
        let parts = try #require(first.layer?.sublayers)
        #expect(parts.count == 2)
        #expect(parts.allSatisfy { $0.animation(forKey: "transform.rotation.z") is CAKeyframeAnimation })
        scene.hovering = false
        #expect(canvas() === first)
        scene.hovering = true
        #expect(canvas() === first)
        try await hosted.until { canvas() == nil }
        scene.hovering = false
        #expect(canvas() == nil)
        scene.hovering = true
        let replay = try #require(canvas())
        #expect(replay !== first)
        scene.reduceMotion = true
        #expect(canvas() == nil)
        scene.reduceMotion = false
        #expect(canvas() == nil)
    }

    private struct DropdownContent: View {
        let probe: DropdownProbe
        var canOpen: @MainActor () -> Bool = { true }
        var body: some View {
            Dropdown(
                titleID: "ui-theme", identifier: "theme",
                choices: [Choice(value: "a", title: "A", identifier: "theme-a"), Choice(value: "b", title: "B", identifier: "theme-b")],
                selected: "a", canOpen: canOpen
            ) { probe.picks.append($0) }
            .backgroundPreferenceValue(DropdownKey.self) { request in
                let _ = probe.record(request)
                Color.clear
            }
        }
    }

    @Test(arguments: [(180, true), (600, false)] as [(CGFloat, Bool)])
    func aCutChoiceIsWholeInItsTooltip(width: CGFloat, cut: Bool) async throws {
        let choice = Choice(value: "a", title: "production-database-frankfurt-01", identifier: "theme-a", detail: "2001:db8:85a3:8d3:1319:8a2e:370:7348")
        let hosted = Hosted(Dropdown(
            titleID: "ui-theme", identifier: "theme", choices: [choice], selected: "a", fills: true, detailed: true
        ) { _ in }.frame(width: width).dropdownHost().frame(width: width), fixture: fixture)
        defer { hosted.close() }
        let tooltips = { hosted.hosting.testDescendants.compactMap { ($0 as? TooltipTarget)?.text } }
        let texts = cut ? [choice.title, choice.detail!] : []
        try await fixture.waitUntil(laying: hosted.hosting) { tooltips() == texts }
        hosted.click()
        try await fixture.waitUntil(laying: hosted.hosting) { AX.find("theme-a", in: hosted.window) != nil && tooltips().count == 2 * texts.count }
        #expect(Set(tooltips()) == Set(texts))
    }

    private func openDropdown(_ hosted: Hosted, _ probe: DropdownProbe) async throws -> DropdownRequest {
        hosted.hosting.layoutSubtreeIfNeeded()
        hosted.click()
        try await fixture.waitUntil(laying: hosted.hosting) { probe.request != nil }
        return try #require(probe.request)
    }

    @Test static func secretBufferTake() {
        let buffer = SecretBuffer()
        buffer.value = "1"
        #expect(buffer.take() == "1")
        #expect(buffer.value == "")
        #expect(buffer.take() == nil)
        buffer.value = "2"
        buffer.clear()
        #expect(buffer.value == "")
    }

    @Test static func arrowsWithNothingSelectedPickAnEnd() {
        let values: [String?] = ["a", "b", "c"]
        #expect(values.neighbour(of: nil, moving: .right) == "a" && values.neighbour(of: nil, moving: .left) == "c")
        #expect([1, 2, 3].neighbour(of: 9, moving: .down, vertical: true) == 1)
        #expect([1, 2, 3].neighbour(of: 9, moving: .up, vertical: true) == 3 && [1, 2, 3].neighbour(of: 9, moving: .down) == nil)
        #expect([1, 2, 3].neighbour(of: 2, moving: .right) == 3 && [1, 2, 3].neighbour(of: 3, moving: .right) == nil)
    }

    @Test func orderedListRowsGrowAndNameTheirItems() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let names = ["db-1", "web-2"]
        let list = OrderedList(identifier: "list", ids: ["id-a", "id-b"], name: { names[$0] }, move: { _, _ in }, remove: { _ in }) { index in
            Color.clear.frame(width: 40, height: index == 0 ? 60 : 4)
        }
        let hosted = Hosted(list.onWhite(), fixture: fixture)
        defer { hosted.close() }
        hosted.window.setContentSize(NSSize(width: 400, height: 200))
        hosted.hosting.layoutSubtreeIfNeeded()
        let tall = try #require(AX.frame("list-0", in: hosted.window))
        let short = try #require(AX.frame("list-1", in: hosted.window))
        #expect(tall.height >= 60 && !tall.insetBy(dx: 0, dy: 1).intersects(short))
        let row = try #require(AX.find("list-1", in: hosted.window))
        #expect(AX.name(row) == "web-2, \(L("ui-list-position", ["index": "2", "count": "2"]))")
        #expect(AX.name(try #require(AX.find("list-1-up", in: hosted.window))) == L("ui-move-up-named", ["name": "web-2"]))
        #expect(AX.name(try #require(AX.find("list-0-down", in: hosted.window))) == L("ui-move-down-named", ["name": "db-1"]))
        #expect(AX.name(try #require(AX.find("list-0-remove", in: hosted.window))) == L("ui-remove-named", ["name": "db-1"]))
    }

    @Test(arguments: [false, true]) func actionButtonFeedback(failure: Bool) async throws {
        let scene = Scene()
        let clock = ManualClock()
        let hosted = Hosted(Observed {
            ActionButton("ui-retry", icon: .copy, identifier: "copy", busy: false, error: scene.error, succeeded: scene.succeeded) {}
        }.environment(\.clock, clock), fixture: fixture)
        defer { hosted.close() }
        let ok = fixture.model.settings.theme.nsColor(.statusOk)
        #expect(!hosted.shows(ok))
        scene.succeeded += 1
        try await fixture.waitUntil { hosted.shows(ok) && clock.waiting == 1 }
        if failure {
            let alert = fixture.model.settings.theme.nsColor(.statusAlert)
            scene.error = "bad"
            try await fixture.waitUntil { hosted.shows(alert) && !hosted.shows(ok) }
            #expect(ActionButton.stateValue(busy: false, success: true, error: "bad") == L("ui-failed"))
            let withText = hosted.pixels(alert)
            scene.error = ""
            try await fixture.waitUntil { (1..<withText).contains(hosted.pixels(alert)) }
            return
        }
        clock.advance(by: .milliseconds(600))
        scene.succeeded += 1
        try await fixture.waitUntil { clock.waiting == 2 }
        clock.advance(by: .milliseconds(600))
        try await Task.sleep(for: .milliseconds(50))
        #expect(hosted.shows(ok))
        clock.advance(by: .milliseconds(600))
        try await fixture.waitUntil { !hosted.shows(ok) }
        #expect(ActionButton.stateValue(busy: false, success: true, error: nil) == L("ui-state-succeeded"))
        #expect(ActionButton.stateValue(busy: false, success: false, error: nil) == "")
        #expect(ActionButton.stateValue(busy: true, success: true, error: nil) == L("ui-in-progress"))
    }

    @Test(arguments: [("Retry", "retry"), ("Turn On Monitoring", "enable")])
    func iconlessButtonKeepsWidthAndName(title: String, id: String) async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = Scene()
        let theme = fixture.model.settings.theme
        let panel = CGFloat(theme.metrics.dockMin) - 2 * theme.spacing(3)
        let hosted = Hosted(Observed {
            ActionButton(title: title, icon: nil, identifier: id, busy: scene.busy, error: scene.error, showsSuccess: scene.showsSuccess) {
                scene.clicks += 1
            }.frame(width: id == "enable" ? panel : nil, alignment: .leading)
        }, fixture: fixture)
        defer { hosted.close() }
        let plain = Hosted(Button {} label: { Text(verbatim: title).font(Font(theme.font(.body))) }.accessibilityIdentifier("plain"), fixture: fixture)
        defer { plain.close() }
        plain.hosting.layoutSubtreeIfNeeded()
        let titleAndPadding = AX.frame(try #require(AX.find("plain", in: plain.window))).width
        func button() throws -> CGRect {
            hosted.hosting.layoutSubtreeIfNeeded()
            let button = try #require(AX.find(id, in: hosted.window))
            #expect(AX.name(button) == title && AX.get(button, "accessibilityRole") as? String == "AXButton")
            #expect(AX.children(button).isEmpty && AX.frame(button).width == titleAndPadding)
            return AX.frame(button)
        }
        _ = try button()
        if id == "enable" {
            let reason = "The remote host refused the connection while monitoring was turned on"
            scene.error = reason
            let named = { (element: NSObject) in AX.name(element) == reason || AX.value(element) == reason }
            try await fixture.waitUntil { AX.all(in: hosted.window).contains(where: named) }
            let frame = try button()
            let text = try #require(AX.all(in: hosted.window).first(where: named))
            #expect(text !== AX.find("enable", in: hosted.window))
            let shown = AX.frame(text)
            #expect(!shown.intersects(frame) && shown.width >= panel / 2 && shown.width <= panel + 0.5)
            return
        }
        let spinner = theme.nsColor(.textSecondary)
        let ok = theme.nsColor(.statusOk)
        let alert = theme.nsColor(.statusAlert)
        #expect(hosted.pixels(spinner, tolerance: 1) == 0)
        scene.busy = true
        _ = try button()
        #expect(hosted.pixels(spinner, tolerance: 1) == 0)
        try await fixture.waitUntil { hosted.pixels(spinner, tolerance: 1) > 0 }
        _ = try button()
        scene.busy = false
        scene.showsSuccess = true
        try await fixture.waitUntil { hosted.shows(ok) }
        _ = try button()
        hosted.click()
        #expect(scene.clicks == 1)
        scene.error = ""
        try await fixture.waitUntil { hosted.shows(alert) && !hosted.shows(ok) }
        _ = try button()
        scene.error = "bad"
        try await fixture.waitUntil { AX.all(in: hosted.window).contains { AX.name($0) == "bad" || AX.value($0) == "bad" } }
        _ = try button()
    }

    @Test func lockBetweenOpenAndPublicationWithholdsDropdownRequest() async throws {
        try await fixture.model.setPassword(current: nil, newPassword: "pw")
        let probe = DropdownProbe()
        var checks = 0
        let hosted = Hosted(DropdownContent(probe: probe) { [fixture] in
            let allowed = !fixture.model.lockedNow
            checks += 1
            if checks == 1 { fixture.lockUnseen() }
            return allowed
        }, fixture: fixture)
        defer { hosted.close() }
        hosted.click()
        try await fixture.waitUntil(laying: hosted.hosting) { probe.request != nil || checks >= 2 }
        #expect(checks >= 2 && probe.request == nil)
    }

    @Test(arguments: [false, true]) func dismissedDropdownIgnoresStalePick(reopen: Bool) async throws {
        let probe = DropdownProbe()
        let hosted = Hosted(DropdownContent(probe: probe), fixture: fixture)
        defer { hosted.close() }
        let stale = try await openDropdown(hosted, probe)
        stale.close(nil)
        if !reopen { stale.close("b") }
        try await fixture.waitUntil(laying: hosted.hosting) { probe.request == nil }
        #expect(probe.picks.isEmpty)
        guard reopen else { return }
        _ = try await openDropdown(hosted, probe)
        stale.close("b")
        hosted.hosting.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(50))
        hosted.hosting.layoutSubtreeIfNeeded()
        #expect(probe.picks.isEmpty)
        try #require(probe.request).close("b")
        #expect(probe.picks == ["b"])
    }

    @Test func windowMotionPolicy() {
        for panel in [true, false] {
            for key in [true, false] {
                #expect(MotionPolicy(visible: false, active: true, key: key, panel: panel) == .hidden)
                #expect(MotionPolicy(visible: true, active: false, key: key, panel: panel) == .unfocused)
                let active = MotionPolicy(visible: true, active: true, key: key, panel: panel)
                #expect(active == (key || panel ? .focused : .unfocused))
            }
        }
    }

    @Test(arguments: [(MotionPolicy.focused, false), (.unfocused, false), (.hidden, false), (.focused, true), (.unfocused, true)])
    func shortMotion(policy: MotionPolicy, reduced: Bool) {
        let tokens = fixture.model.settings.theme.motion
        let motion = Motion(tokens: tokens, policy: policy, reduceMotion: reduced)
        let active = policy == .focused && !reduced
        let animations = [
            motion.hover, motion.press(true), motion.press(false), motion.enter(tokens.switchSlide),
            motion.move(tokens.chartScale), motion.exit(tokens.disappear), motion.slide,
        ]
        for animation in animations {
            #expect((animation != nil) == active)
        }
        let spring = motion.slide(keyPath: "position")
        let group = motion.rowEntrance(0, fadeOnly: false)
        let enter = motion.rowAction(show: true)
        let leave = motion.rowAction(show: false)
        if active {
            #expect(enter?.duration == 0.1)
            #expect(leave?.duration == 0.08)
            #expect(enter?.animations?.compactMap { ($0 as? CABasicAnimation)?.keyPath } == ["opacity", "transform.translation.x"])
            #expect(leave?.animations?.compactMap { ($0 as? CABasicAnimation)?.keyPath } == ["opacity"])
        }
        let layers: [CAAnimation?] = [spring, group, enter, leave, motion.keyframes("opacity"), motion.basic("opacity")]
        for animation in layers {
            #expect((animation != nil) == active)
            if let animation { #expect(animation.preferredFrameRateRange == policy.range) }
        }
        for child in group?.animations ?? [] { #expect(child.preferredFrameRateRange == policy.range) }
        #expect((motion.editorResize != nil) == (policy != .hidden && !reduced))
        if let spring {
            #expect(Double(spring.mass) == tokens.slideMass)
            #expect(Double(spring.stiffness) == tokens.slideStiffness)
            #expect(Double(spring.damping) == tokens.slideDamping)
            #expect(spring.duration == spring.settlingDuration)
        }
        let normal = Motion(tokens: tokens, policy: .focused, reduceMotion: false)
        for duration in [tokens.appearOpacity, tokens.page] {
            let expected = normal.enter(reduced ? tokens.reducedFade : duration)
            #expect(motion.fadeIn(duration) == (policy == .focused ? expected : nil))
        }
    }

    @Test func spinnerChangesOnBackgroundTicksAndLoopsAfterTwelveSteps() {
        func phase(_ step: Int) -> Double {
            (Double(step) * Spinner.degreesPerStep).truncatingRemainder(dividingBy: 45)
        }
        #expect(phase(0) != phase(6))
        #expect(phase(0) == phase(12))
    }

    @Test static func oneClockForManySpinners() async {
        await #expect(processExitsWith: .success) { @MainActor in
            try await ControlTests.checkSpinnerClock()
        }
    }

    private static func checkSpinnerClock() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let scene = Scene()
        let clock = SpinnerClock.shared
        let hosted = Hosted(Observed {
            VStack {
                ForEach(0..<scene.spinners, id: \.self) { _ in Spinner() }
            }
            .environment(\._accessibilityReduceMotion, scene.reduceMotion)
        }, fixture: fixture)
        defer { hosted.close() }
        try await fixture.waitUntil(laying: hosted.hosting) { clock.subscribers == 5 }
        #expect(clock.timerCount == 1)
        scene.reduceMotion = true
        try await fixture.waitUntil(laying: hosted.hosting) { clock.timerCount == 0 }
        scene.reduceMotion = false
        try await fixture.waitUntil(laying: hosted.hosting) { clock.subscribers == 5 && clock.timerCount == 1 }
        scene.spinners = 0
        try await fixture.waitUntil(laying: hosted.hosting) { clock.subscribers == 0 && clock.timerCount == 0 }
    }

    @Test func textInputError() async throws {
        let scene = Scene()
        let hosted = Hosted(Observed {
            TextInput("ui-retry", text: .constant("x"), identifier: "name", error: scene.error)
        }, fixture: fixture)
        defer { hosted.close() }
        let alert = fixture.model.settings.theme.nsColor(.statusAlert)
        let warning = fixture.model.settings.theme.nsColor(.statusWarn)
        #expect(!hosted.shows(alert))
        scene.error = "bad"
        try await fixture.waitUntil { hosted.shows(alert) && hosted.shows(warning) }
        scene.error = ""
        try await fixture.waitUntil { !hosted.shows(alert) && !hosted.shows(warning) }
    }

    @Test func segControlPicksAndReadsAsRadioGroup() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = Scene()
        let theme = fixture.model.settings.theme
        let hosted = Hosted(Observed {
            SegControl(
                labelID: "ui-theme",
                choices: ["a", "b", "c"].map { Choice(value: $0, title: $0.uppercased(), identifier: "seg-\($0)") },
                selected: scene.segment
            ) { scene.segment = $0 }
        }.background(theme.color(.panel)).onWhite(), fixture: fixture)
        defer { hosted.close() }
        let group = try #require(AX.all(in: hosted.window).first { AX.get($0, "accessibilityRole") as? String == "AXRadioGroup" })
        #expect(AX.name(group) == L("ui-theme"))
        let radios = {
            AX.all(in: hosted.window).filter { AX.get($0, "accessibilityRole") as? String == "AXRadioButton" }.sorted { AX.frame($0).minX < AX.frame($1).minX }
        }
        #expect(radios().map(AX.name) == ["A", "B", "C"])
        #expect(radios().compactMap(AX.identifier) == ["seg-a", "seg-b", "seg-c"])
        #expect(radios().map(AX.value) == ["1", "0", "0"])
        hosted.click()
        try await fixture.waitUntil { scene.segment == "b" }
        AX.press(try #require(AX.find("seg-c", in: hosted.window)))
        try await fixture.waitUntil { scene.segment == "c" }
        try await fixture.waitUntil { radios().map(AX.value) == ["0", "0", "1"] }
    }

    @Test func optionListReadsAsRadioGroupAndSaysWhatIsDisabled() async throws {
        AX.enable(true)
        defer { AX.enable(false) }
        let scene = Scene()
        let hosted = Hosted(Observed {
            OptionList(labelID: "ui-theme", choices: ["a", "b", "c"].map {
                Choice(value: $0, title: $0.uppercased(), identifier: "option-\($0)", enabled: $0 != "b", detail: "About \($0)")
            }, selected: scene.segment) { scene.segment = $0 }
        }.onWhite(), fixture: fixture)
        defer { hosted.close() }
        let radios = {
            AX.all(in: hosted.window).filter { AX.get($0, "accessibilityRole") as? String == "AXRadioButton" }.sorted { AX.frame($0).minY > AX.frame($1).minY }
        }
        #expect(radios().map(AX.name) == ["A", "B", "C"] && radios().map(AX.enabled) == [true, false, true])
        #expect(radios().map { AX.get($0, "accessibilityHelp", legacy: "AXHelp") as? String } == ["About a", "About b", "About c"])
        hosted.click()
        #expect(scene.segment == "a")
        AX.press(try #require(AX.find("option-c", in: hosted.window)))
        try await fixture.waitUntil { radios().map(AX.value) == ["0", "0", "1"] }
    }

    private struct FocusRow: View {
        let scene: Scene
        @FocusState private var focused: Bool

        var body: some View {
            Color.clear.focusable(interactions: .edit).focused($focused).onChange(of: scene.focused) { focused = scene.focused }
        }
    }

    @MainActor struct Scrollers {
        private func styleChanged() async {
            NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
            await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
        }

        private func rejoin(_ hosted: Hosted) {
            hosted.window.contentView = nil
            hosted.window.contentView = hosted.hosting
        }

        @Test func overlayScrollViewStaysOverlay() async throws {
            let scroll = OverlayScrollView()
            scroll.frame = NSRect(x: 0, y: 0, width: 200, height: 100)
            scroll.hasVerticalScroller = true
            scroll.documentView = NSView(frame: NSRect(x: 0, y: 0, width: 200, height: 1000))
            #expect(scroll.scrollerStyle == .overlay)
            scroll.scrollerStyle = .legacy
            #expect(scroll.scrollerStyle == .overlay)
            await styleChanged()
            #expect(scroll.scrollerStyle == .overlay)
            scroll.tile()
            #expect(scroll.contentView.frame.width == 200)
        }

        @Test func aStyleSetByTheFrameworkIsTakenBack() async throws {
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let hosted = Hosted(ScrollView { Color.clear.frame(height: 1000).overlayScrollers() }, fixture: fixture)
            defer { hosted.close() }
            let scroll = try #require(scrollViews(in: hosted).first)
            scroll.scrollerStyle = .legacy
            #expect(scroll.scrollerStyle == .overlay)
        }

        @Test func anEdgeFadesOnlyWhileMoreContentLiesBeyondIt() async throws {
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let scene = Scene()
            let hosted = Hosted(Observed {
                ScrollView { Color.clear.frame(height: scene.mounted ? 1000 : 40).overlayScrollers(fade: .panel) }
            }, fixture: fixture)
            defer { hosted.close() }
            let scroll = try #require(scrollViews(in: hosted).first)
            let fade = try #require(scroll.subviews.compactMap { $0 as? EdgeFade }.first)
            #expect(fade.frame == scroll.contentView.frame && fade.hitTest(NSPoint(x: 5, y: 5)) == nil)
            for (y, edges) in [(0, [false, true]), (400, [true, true]), (920, [true, false]), (0, [false, true])] {
                scroll.contentView.scroll(to: NSPoint(x: 0, y: CGFloat(y)))
                #expect([fade.top, fade.bottom] == edges, "at \(y)")
            }
            scene.mounted = false
            try await hosted.until { !fade.top && !fade.bottom }
        }

        @Test func aFadedEdgeYieldsToTheFocusInside() async throws {
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let scene = Scene()
            let hosted = Hosted(Observed {
                ScrollView { FocusRow(scene: scene).frame(height: 1000).overlayScrollers(fade: .panel) }
            }, fixture: fixture)
            defer { hosted.close() }
            let scroll = try #require(scrollViews(in: hosted).first)
            let fade = try #require(scroll.subviews.compactMap { $0 as? EdgeFade }.first)
            #expect(fade.bottom)
            for focused in [true, false] {
                scene.focused = focused
                try await hosted.until { fade.bottom != focused }
            }
        }

        @Test func overlayScrollersFollowStyleChangesAndRemounts() async throws {
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            let scene = Scene()
            let hosted = Hosted(Observed {
                if scene.mounted {
                    ScrollView { Color.clear.frame(height: 1000).overlayScrollers() }
                }
            }, fixture: fixture)
            defer { hosted.close() }
            let first = try #require(scrollViews(in: hosted).first)
            #expect(first.scrollerStyle == .overlay)
            first.scrollerStyle = .legacy
            await styleChanged()
            try await fixture.waitUntil { first.scrollerStyle == .overlay }
            first.scrollerStyle = .legacy
            rejoin(hosted)
            #expect(first.scrollerStyle == .overlay)
            scene.mounted = false
            try await fixture.waitUntil { scrollViews(in: hosted).isEmpty }
            scene.mounted = true
            try await fixture.waitUntil { !scrollViews(in: hosted).isEmpty }
            let second = try #require(scrollViews(in: hosted).first)
            #expect(second !== first && second.scrollerStyle == .overlay)
        }

        @Test func overlayScrollersChangeOnlyTheirOwnScrollView() async throws {
            let fixture = try await Fixture.make(Fixture.populated)
            defer { fixture.model.shutdown() }
            @ViewBuilder func content(_ modified: Bool) -> some View {
                let view = Color.clear.frame(height: 1000)
                if modified { view.overlayScrollers() } else { view }
            }
            for inner in [true, false] {
                let hosted = Hosted(ScrollView {
                    VStack {
                        ScrollView { content(inner) }.frame(height: 40)
                        content(!inner)
                    }
                }, fixture: fixture)
                defer { hosted.close() }
                let scrolls = scrollViews(in: hosted)
                try #require(scrolls.count == 2)
                for scroll in scrolls { scroll.scrollerStyle = .legacy }
                rejoin(hosted)
                #expect(scrolls.map(\.scrollerStyle) == (inner ? [.legacy, .overlay] : [.overlay, .legacy]))
            }
        }

        private func scrollViews(in hosted: Hosted) -> [NSScrollView] {
            hosted.hosting.layoutSubtreeIfNeeded()
            return hosted.hosting.testDescendants.compactMap { $0 as? NSScrollView }
        }
    }
}
