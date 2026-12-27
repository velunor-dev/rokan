// Exercise the settings through their accessibility controls with the mock Rust catalog and settings writer.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct MenuBarSectionTests {
    private let ids = Fixture.Showcase.hosts

    @Test func categoryOrderIncludesMenuBar() async throws {
        let s = try await Scene()
        defer { s.close() }
        let order = SettingsPage.Category.allCases
        #expect(order.neighbour(of: .monitor, moving: .down, vertical: true) == .costs)
        #expect(order.neighbour(of: .costs, moving: .down, vertical: true) == .menuBar)
        #expect(order.neighbour(of: .menuBar, moving: .down, vertical: true) == .security)
        s.mountRoot()
        try s.host.press("settings-menubar")
        #expect(s.host.element("settings-pin-add") != nil)
        #expect(AX.name(try #require(s.host.element("settings-menubar"))) == L("ui-settings-menubar"))
    }

    @Test func listShowsPinsInOrderWithState() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.fixture.app.mockFailNext(call: MockCall.startPin)
        try await s.pins.pin(ids[1]).get()
        try await s.pins.pin(ids[0]).get()
        try await s.fixture.waitUntil { s.pins.snapshot.rows.map(\.state) == [.failed, .live] }
        s.mount()
        let rows = s.pins.snapshot.rows
        for row in rows {
            #expect(s.host.texts.contains(row.name))
            let label = PinIcon.label(row: row, ordinal: 1, locked: false, usage: s.stores.monitor.reading(row.connection).usage,
                                      metrics: s.pins.snapshot.metrics)
            #expect(s.host.texts.contains(label))
        }
        #expect(s.host.texts.contains(L("ui-failed")))
        #expect(s.host.texts.contains(L("ui-host-status-connected")))
        let first = try #require(s.host.element("settings-pin-unpin-\(ids[1])"))
        let second = try #require(s.host.element("settings-pin-unpin-\(ids[0])"))
        #expect(AX.frame(first).midY > AX.frame(second).midY)
    }

    @Test func moveUpAndDownCallMovePin() async throws {
        let s = try await Scene()
        defer { s.close() }
        for id in ids.prefix(2) { try await s.pins.pin(id).get() }
        s.mount()
        #expect(s.host.element("settings-pin-up-\(ids[0])") == nil)
        #expect(s.host.element("settings-pin-down-\(ids[1])") == nil)
        try s.host.press("settings-pin-down-\(ids[0])")
        try await s.fixture.waitUntil { s.pins.snapshot.rows.map(\.connection) == [ids[1], ids[0]] }
        try s.host.press("settings-pin-up-\(ids[0])")
        try await s.fixture.waitUntil { s.pins.snapshot.rows.map(\.connection) == Array(ids.prefix(2)) }
    }

    @Test func listWritesAreSerial() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (a, b, c) = (ids[0], ids[1], ids[3])
        for id in [a, b, c] { try await s.pins.pin(id).get() }
        s.mount()
        try await s.fixture.waitUntil { s.host.element("settings-pin-add").map(AX.enabled) == true }

        let app = s.fixture.app
        let before = app.mockCalls(call: MockCall.saveSettings)
        #expect(app.mockHold(call: MockCall.saveSettings))
        defer { _ = app.mockRelease(call: MockCall.saveSettings) }
        try s.host.press("settings-pin-down-\(a)")
        try await s.fixture.waitUntil { app.mockCalls(call: MockCall.saveSettings) > before }
        for control in ["down-\(b)", "up-\(b)", "unpin-\(b)", "add"] {
            #expect(!AX.enabled(try #require(s.host.element("settings-pin-\(control)"))))
        }
        try s.host.press("settings-pin-down-\(b)")
        #expect(app.mockRelease(call: MockCall.saveSettings))
        try await s.fixture.waitUntil {
            !s.rows.status("pin-row-\(a)").isWriting && !s.rows.status("pin-row-\(b)").isWriting
                && s.host.element("settings-pin-add").map(AX.enabled) == true
        }
        #expect(s.pins.snapshot.rows.map(\.connection) == [b, a, c])
        #expect(app.mockCalls(call: MockCall.saveSettings) == before + 1)
        try s.host.press("settings-pin-down-\(b)")
        try await s.fixture.waitUntil { s.pins.snapshot.rows.map(\.connection) == [a, b, c] }
    }

    @Test func unpinFromList() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.pins.pin(ids[0]).get()
        s.mount()
        try s.host.press("settings-pin-unpin-\(ids[0])")
        try await s.fixture.waitUntil { s.pins.snapshot.rows.isEmpty && s.host.element("settings-pin-unpin-\(ids[0])") == nil }
    }

    @Test func addListsUnpinnedConnectionsWithCompleteRoutes() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.pins.pin(ids[0]).get()
        s.stores.hosts.setQuery("nothing matches this")
        #expect(s.stores.hosts.snapshot.shown == 0)
        s.mount()
        try await s.openAdd(expecting: ids[3])
        #expect(s.host.element("settings-pin-choice-\(ids[0])") == nil)
        #expect(s.host.element("settings-pin-choice-\(ids[2])") == nil)
        let editor = s.stores.editor
        try await editor.open(id: ids[3], group: nil).get()
        editor.setJump(jump: [ids[2]])
        _ = try await editor.save().get()
        try await s.fixture.waitUntil { s.host.element("settings-pin-choice-\(ids[3])") == nil }
        #expect(s.host.element("settings-pin-choice-\(ids[1])") != nil)
        try await s.pins.unpin(ids[0]).get()
        try await s.fixture.waitUntil { s.host.element("settings-pin-choice-\(ids[0])") != nil }
    }

    @Test func addDisabledAtLimitWithHint() async throws {
        let s = try await Scene()
        defer { s.close() }
        for index in [0, 1, 3, 4] { try await s.pins.pin(ids[index]).get() }
        s.mount()
        #expect(!AX.enabled(try #require(s.host.element("settings-pin-add"))))
        #expect(s.host.texts.contains(L("ui-pin-limit-hint")))
    }

    @Test func addByKeyboard() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.mount()
        let choices = try await s.stores.forwards.hostChoices().get()
        let first = try #require(choices.first { $0.id != ids[2] })
        #expect(AX.value(try #require(s.host.element("settings-pin-add"))) == L("ui-pin-add-placeholder"))
        try await s.fixture.waitUntil { s.host.element("settings-pin-add").map(AX.enabled) == true }
        let window = s.host.window
        window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        window.orderFrontRegardless()
        window.recalculateKeyViewLoop()
        let root = try #require(window.contentView)
        let frame = AX.frame(try #require(s.host.element("settings-pin-add")))
        let views = sequence(first: root, next: { $0.nextKeyView }).dropFirst().prefix { $0 !== root }
        let add = try #require(views.first { window.convertToScreen($0.convert($0.bounds, to: nil)) == frame })
        try #require(window.makeFirstResponder(add))
        try s.key("\r", code: 36)
        try await s.fixture.waitUntil { s.host.element("settings-pin-choice-\(first.id)") != nil }
        try s.key("\u{f701}", code: 125)
        try s.key("\r", code: 36)
        try await s.fixture.waitUntil { s.pins.snapshot.rows.map(\.connection) == [first.id] }
    }

    @Test func styleSegmentedSetsStyle() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.pins.setShowNames(false).get()
        try await s.pins.setMetricOrder([.memory, .cpu, .disk]).get()
        try await s.pins.setMetrics([.memory, .cpu]).get()
        s.mount()
        for (name, style) in [("rings", PinStyle.rings), ("number", .number), ("bars", .bars)] {
            try s.host.press("settings-pin-\(name)")
            try await s.fixture.waitUntil { s.pins.snapshot.style == style }
            for (host, memory, cpu) in [("prod-web", 65, 24), ("prod-db", 84, 51)] {
                var label = "\(host), \(L(PinState.live.titleID)), \(L(PinMetric.memory.titleID)) \(memory)%"
                if style != .number { label += ", \(L(PinMetric.cpu.titleID)) \(cpu)%" }
                #expect(s.host.texts.filter { $0 == label }.count == 1)
            }
        }
    }

    @Test func metricSwitchesKeepOrderAndAtLeastOne() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.pins.setMetricOrder([.disk, .memory, .cpu]).get()
        try await s.pins.setMetrics([.disk, .cpu]).get()
        s.mount()
        try s.host.press("settings-pin-memory")
        try await s.fixture.waitUntil { s.pins.snapshot.metrics == [.disk, .memory, .cpu] }
        try s.host.press("settings-pin-cpu")
        try await s.fixture.waitUntil { s.pins.snapshot.metrics == [.disk, .memory] }
        try s.host.press("settings-pin-disk")
        try await s.fixture.waitUntil { s.pins.snapshot.metrics == [.memory] }
        #expect(!AX.enabled(try #require(s.host.element("settings-pin-memory"))))
        #expect(AX.enabled(try #require(s.host.element("settings-pin-disk"))))
    }

    @Test func disabledMetricCanMoveAndReopensInPlace() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.pins.setMetrics([.cpu, .memory]).get()
        s.mount()
        #expect(s.host.texts.contains { $0.contains(L("ui-pin-example")) })
        let grip = try #require(s.host.element("settings-pin-grip-disk"))
        #expect(AX.perform(L("ui-move-up"), on: grip))
        try await s.fixture.waitUntil { s.pins.snapshot.metricOrder == [.cpu, .disk, .memory] }
        #expect(s.pins.snapshot.metrics == [.cpu, .memory])
        try s.host.press("settings-pin-disk")
        try await s.fixture.waitUntil { s.pins.snapshot.metrics == [.cpu, .disk, .memory] }
    }

    @Test func metricWritesAreSerial() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.mount()
        let app = s.fixture.app
        let before = app.mockCalls(call: MockCall.saveSettings)
        #expect(app.mockHold(call: MockCall.saveSettings))
        defer { _ = app.mockRelease(call: MockCall.saveSettings) }
        try s.host.press("settings-pin-cpu")
        try await s.fixture.waitUntil { app.mockCalls(call: MockCall.saveSettings) > before }
        s.mount()
        for id in ["cpu", "memory", "disk"] {
            #expect(!AX.enabled(try #require(s.host.element("settings-pin-\(id)"))))
        }
        try s.host.press("settings-pin-disk")
        #expect(app.mockRelease(call: MockCall.saveSettings))
        try await s.fixture.waitUntil {
            s.pins.snapshot.metrics == [.memory, .disk] && s.host.element("settings-pin-cpu").map(AX.enabled) == true
        }
        #expect(app.mockCalls(call: MockCall.saveSettings) == before + 1)
    }

    @Test func showNamesAndHideWhenLockedSwitches() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.mount()
        try s.host.press("settings-pin-show-names")
        try await s.fixture.waitUntil { !s.pins.snapshot.showNames }
        try s.host.press("settings-pin-hide-when-locked")
        try await s.fixture.waitUntil { s.pins.snapshot.hideWhenLocked }
        try s.host.press("settings-pin-hide-default")
        try await s.fixture.waitUntil { !s.pins.snapshot.hideDefault }
    }

    @Test(arguments: ["add", "down", "up", "unpin", "rings", "cpu", "memory", "disk", "show-names", "hide-when-locked", "hide-default"])
    func eachWriteFailureShowsOnItsRow(action: String) async throws {
        let s = try await Scene()
        defer { s.close() }
        for id in ids.prefix(2) { try await s.pins.pin(id).get() }
        s.mount()
        let key: String
        let button: String
        switch action {
        case "add":
            try await s.openAdd(expecting: ids[3])
            key = "add"
            button = "choice-\(ids[3])"
        case "up", "down", "unpin":
            let id = ids[action == "up" ? 1 : 0]
            key = "row-\(id)"
            button = "\(action)-\(id)"
        case "rings":
            key = "style"
            button = action
        default:
            key = action
            button = action
        }
        s.fixture.app.mockFailNext(call: MockCall.saveSettings)
        try s.host.press("settings-pin-\(button)")
        try await s.fixture.waitUntil {
            guard let message = s.rows.status("pin-\(key)").error else { return false }
            return !message.isEmpty && s.host.texts.contains(message)
        }
        let message = try #require(s.rows.status("pin-\(key)").error)
        let label = try #require(AX.all(in: s.host.window).first { AX.name($0) == message || AX.value($0) == message })
        let control = try #require(s.host.element("settings-pin-\(action == "add" ? "add" : button)"))
        #expect(AX.enabled(control))
        #expect(abs(AX.frame(label).midY - AX.frame(control).midY) < CGFloat(s.fixture.model.settings.theme.metrics.h28))
    }

    @Test func unseenLockPreventsAddOverlay() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.fixture.model.setPassword(current: nil, newPassword: "pw")
        let catalog = try await s.stores.forwards.hostChoices().get()
        s.mount()
        try await s.fixture.waitUntil { s.host.element("settings-pin-add").map(AX.enabled) == true }
        let add = try #require(s.host.element("settings-pin-add"))
        s.fixture.lockUnseen()
        AX.press(add)
        #expect(s.fixture.model.lockedNow && !s.fixture.model.lock.locked)
        let texts = s.host.texts
        for choice in catalog {
            #expect(!texts.contains(choice.name))
        }
        #expect(s.host.element("settings-pin-choice-\(ids[0])") == nil)
    }

    @Test func lockedRemovesSettingsAndShowsNoNames() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.fixture.model.setPassword(current: nil, newPassword: "pw")
        try await s.pins.pin(ids[0]).get()
        s.mountRoot()
        try s.host.press("settings-menubar")
        let row = try #require(s.pins.snapshot.rows.first)
        #expect(s.host.texts.contains(row.name))
        try await s.openAdd(expecting: ids[1])
        let catalog = try await s.stores.forwards.hostChoices().get()
        let app = s.fixture.app
        let before = app.mockCalls(call: MockCall.connections)
        #expect(app.mockHold(call: MockCall.connections))
        defer { _ = app.mockRelease(call: MockCall.connections) }
        s.stores.hosts.setQuery("no visible hosts")
        try await s.fixture.waitUntil { app.mockCalls(call: MockCall.connections) > before }
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.host.element("lock-title") != nil }
        #expect(app.mockRelease(call: MockCall.connections))
        #expect(s.host.element("settings-menubar") == nil)
        let tree = AX.all(in: s.host.window).flatMap { [AX.name($0), AX.value($0), AX.identifier($0) ?? ""] }
        for choice in catalog {
            #expect(!tree.contains { $0.contains(choice.name) || $0.contains(choice.id) })
        }
    }

    @MainActor private final class Scene {
        let fixture: Fixture
        let stores: Stores
        let window = WindowState()
        let host = TestStatusHost()
        var pins: PinsStore { stores.pins }
        var rows: SettingsRows { window.settingsRows }

        init() async throws {
            (fixture, stores) = try await Fixture.stores(.showcase)
            if fixture.model.screen == .welcome { fixture.model.finishWelcome() }
            try await fixture.waitUntil { self.fixture.model.screen == .shell && self.stores.hosts.snapshot.shown > 0 }
            host.window.setContentSize(NSSize(width: 1440, height: 900))
        }

        func close() {
            host.close()
            fixture.model.shutdown()
        }

        func mount() {
            host.present(NSHostingView(rootView: MenuBarSection(rows: rows)
                .frame(maxWidth: .infinity, maxHeight: .infinity).dropdownHost()
                .environment(stores.pins).environment(stores.monitor).environment(stores.hosts).environment(stores.forwards)
                .environment(fixture.model.settings).environment(fixture.model)))
        }

        func mountRoot() {
            fixture.model.page = .settings
            host.present(NSHostingView(rootView: Root(model: fixture.model, registry: ShortcutRegistry(),
                                                      stores: stores, quit: {}, confirm: { _ in false })
                    .environment(fixture.model.settings).environment(window)))
        }

        func openAdd(expecting id: String) async throws {
            try await fixture.waitUntil { self.host.element("settings-pin-add").map(AX.enabled) == true }
            try host.press("settings-pin-add")
            try await fixture.waitUntil { self.host.element("settings-pin-choice-\(id)") != nil }
        }

        func key(_ chars: String, code: UInt16) throws {
            let event = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [],
                                                     timestamp: 0, windowNumber: host.window.windowNumber, context: nil,
                                                     characters: chars, charactersIgnoringModifiers: chars, isARepeat: false, keyCode: code))
            host.window.sendEvent(event)
        }
    }
}
