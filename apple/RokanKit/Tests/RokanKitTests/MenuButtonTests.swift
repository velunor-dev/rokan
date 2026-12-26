// Tests dropdown dismissal and focus changes. Order the offscreen window in so it can receive keys
// and use a stand-in terminal to catch events that escape the menu.
import AppKit
import Observation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private final class KeySink: NSView, NSTableViewDataSource {
    func numberOfRows(in tableView: NSTableView) -> Int { 1 }
    func tableView(_ tableView: NSTableView, objectValueFor tableColumn: NSTableColumn?, row: Int) -> Any? { nil }

    var keys: [String] = []

    @objc func choose(_ item: NSMenuItem) { keys.append(item.title) }

    override var acceptsFirstResponder: Bool { true }

    override func keyDown(with event: NSEvent) {
        keys.append(event.characters ?? "")
    }
}

private struct Sink: NSViewRepresentable {
    let view: KeySink

    func makeNSView(context: Context) -> KeySink { view }

    func updateNSView(_ view: KeySink, context: Context) {}
}

@MainActor @Observable private final class Target {
    var id = "a"
    var picked: [String] = []
    var spied = false
    var choices = [Choice(value: "x", title: "X", identifier: "menu-x")]
}

private struct Menu: View {
    let target: Target
    let sink: KeySink
    let keyboard: Bool
    @FocusState private var focused: Bool

    var body: some View {
        let spied = target.spied
        VStack {
            Button("Spy") { target.spied = true }
                .accessibilityIdentifier("spy")
                .anchorPreference(key: DropdownKey.self, value: .bounds) { [target] anchor in
                    guard spied else { return nil }
                    return .actions(anchor, title: "Spy", entries: [MenuEntry(title: "Spied", icon: .copy, identifier: "spied") {}]) {
                        target.spied = false
                        target.picked.append("dismiss")
                    } cancel: {
                        target.spied = false
                        target.picked.append("cancel")
                    }
                }
            MenuButton(
                labelID: "ui-more", value: "", identifier: "menu", choices: target.choices,
                selected: "", target: target.id, pick: { [target] in target.picked.append("\(target.id):\($0)") }
            ) { _ in Text(verbatim: "More") }
            RokanMenu {
                MenuEntry(title: "Disabled", icon: .x, enabled: false, identifier: "disabled") {}
                MenuEntry.separator
                MenuEntry.choice(title: "First", checked: true, identifier: "first") { target.picked.append("first") }
                MenuEntry(title: "Group", icon: .folder, identifier: "group", children: [
                    MenuEntry(title: "Nested", icon: .copy, identifier: "nested") { target.picked.append("nested") },
                ]) {}
            } label: { Text(verbatim: "Actions") }
            .accessibilityIdentifier("actions")
            if keyboard {
                Button("Keyboard") {}.focusable().focused($focused)
                    .onChange(of: target.id) { focused = target.id == "keyboard" }
                    .rokanContextMenu("Keyboard") { MenuEntry(title: "Key", icon: .copy, identifier: "key-action") { target.picked.append("key") } }
            }
            Sink(view: sink).frame(width: 100, height: 100)
                .rokanContextMenu("Test") { MenuEntry(title: "Context", icon: .copy, identifier: "context") { target.picked.append("context") } }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .dropdownHost()
    }
}

@MainActor @Suite(.serialized) struct MenuButtonTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let target = Target()
        let sink = KeySink()
        let window: NSWindow

        static func make(keyboard: Bool = false) async throws -> Scene {
            let fixture = try await Fixture.make(Fixture.showcase)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            let scene = Scene(fixture: fixture, window: window)
            let view = Menu(target: scene.target, sink: scene.sink, keyboard: keyboard)
                .environment(fixture.model.settings).environment(WindowState())
                .environment(\._accessibilityReduceMotion, false)
            AX.enable(true)
            window.contentView = NSHostingView(rootView: view)
            window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
            window.orderFrontRegardless()
            #expect(window.makeFirstResponder(scene.sink))
            return scene
        }

        func close() {
            window.contentView = nil
            window.close()
            AX.enable(false)
            fixture.model.shutdown()
        }

        func until(_ condition: @MainActor () -> Bool) async throws {
            try await fixture.waitUntil(laying: window.contentView, condition)
        }

        var open: Bool { AX.find("menu-x", in: window) != nil }

        func openMenu() async throws {
            try await until { AX.find("menu", in: window) != nil }
            AX.press(try #require(AX.find("menu", in: window)))
            try await until { open }
        }

        func actions() async throws {
            try await until { AX.find("actions", in: window) != nil }
            AX.press(try #require(AX.find("actions", in: window)))
            try await until { AX.find("first", in: window) != nil && window.firstResponder !== sink }
        }

        func key(_ characters: String, code: UInt16) {
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
            )!
            window.sendEvent(event)
        }
    }

    @Test(arguments: [false, true])
    func exitingMenuRefusesAnotherPress(cancel: Bool) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.actions()
        let first = try #require(AX.find("first", in: s.window) as? NSView)
        let event = try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: first.convert(.zero, to: nil),
                                                   modifierFlags: [], timestamp: 0, windowNumber: s.window.windowNumber,
                                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        if cancel { s.key("\u{1b}", code: 53) } else { first.mouseDown(with: event) }
        first.mouseDown(with: event)
        #expect(!first.accessibilityPerformPress())
        try await s.until { AX.find("first", in: s.window) == nil && (cancel || !s.target.picked.isEmpty) }
        #expect(s.target.picked == (cancel ? [] : ["first"]))
    }

    @Test func arrowKeysKeepTheRowOfALongDropdownClearOfTheFadedEdges() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.target.choices += (1..<12).map { Choice(value: "\($0)", title: "Row \($0)", identifier: "menu-\($0)") }
        try await s.openMenu()
        let scroll = try #require(s.window.contentView?.testDescendants.compactMap { $0 as? NSScrollView }.first)
        let metrics = s.fixture.model.settings.theme.metrics
        let (row, clear, inset) = (CGFloat(metrics.h28), CGFloat(metrics.edgeFade), s.fixture.model.settings.theme.spacing(0))
        let content = try #require(scroll.documentView).bounds
        for (step, index) in (Array(0..<12) + (0..<11).reversed()).enumerated() {
            s.key(step < 12 ? "\u{f701}" : "\u{f700}", code: step < 12 ? 125 : 126)
            let top = inset + CGFloat(index) * row
            try await s.until {
                let visible = scroll.documentVisibleRect
                return visible.minY <= max(content.minY, top - clear) + 0.5 && visible.maxY >= min(content.maxY, top + row + clear) - 0.5
            }
        }
    }

    @Test func menuKeysSkipDisabledItemsAndEnterSubmenus() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.actions()
        let first = try #require(AX.find("first", in: s.window))
        #expect(AX.name(first) == "First")
        #expect(AX.value(first) == "✓")
        #expect(AX.get(first, "accessibilityRole") as? String == "AXMenuItem")
        #expect(AX.all(in: s.window).contains { AX.get($0, "accessibilityRole") as? String == "AXMenu" && !AX.name($0).isEmpty })
        #expect(!AX.enabled(try #require(AX.find("disabled", in: s.window))))
        s.key("\u{f701}", code: 125)
        try await s.until { AX.selected(first) }
        s.key("\u{f701}", code: 125)
        s.key("\u{f703}", code: 124)
        try await s.until { AX.find("nested", in: s.window) != nil }
        s.key("\u{f702}", code: 123)
        try await s.until { AX.find("nested", in: s.window) == nil }
        s.key("\u{f703}", code: 124)
        try await s.until { AX.find("nested", in: s.window) != nil }
        s.key("\r", code: 36)
        try await s.until { s.target.picked == ["nested"] && AX.find("first", in: s.window) == nil }
        #expect(s.sink.keys.isEmpty)
    }

    @Test func escapeAndOutsideClickDismissActions() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.actions()
        s.key("\u{1b}", code: 53)
        try await s.until { AX.find("first", in: s.window) == nil }
        try await s.actions()
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = try #require(NSEvent.mouseEvent(with: type, location: CGPoint(x: 5, y: 5), modifierFlags: [],
                                                       timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: s.window.windowNumber,
                                                       context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            let hit = try #require(s.window.contentView?.hitTest(event.locationInWindow))
            if type == .leftMouseDown { hit.mouseDown(with: event) } else { hit.mouseUp(with: event) }
        }
        try await s.until { AX.find("first", in: s.window) == nil }
        #expect(s.target.picked.isEmpty)
        #expect(s.sink.keys.isEmpty)
    }

    @Test(arguments: ["escape", "outside", "resign"])
    func onlyEscapeReturnsAnActionMenuToItsTrigger(how: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { AX.find("spy", in: s.window) != nil }
        AX.press(try #require(AX.find("spy", in: s.window)))
        try await s.until { AX.find("spied", in: s.window) != nil && s.window.firstResponder !== s.sink }
        switch how {
        case "escape": s.key("\u{1b}", code: 53)
        case "outside":
            let event = try #require(NSEvent.mouseEvent(with: .leftMouseDown, location: CGPoint(x: 5, y: 5), modifierFlags: [],
                                                       timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: s.window.windowNumber,
                                                       context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            try #require(s.window.contentView?.hitTest(event.locationInWindow)).mouseDown(with: event)
        default: NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: s.window)
        }
        try await s.until { AX.find("spied", in: s.window) == nil }
        #expect(s.target.picked == [how == "escape" ? "cancel" : "dismiss"])
    }

    @Test func losingTheKeyWindowDismissesTheMenuWithoutPicking() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.actions()
        NotificationCenter.default.post(name: NSWindow.didResignKeyNotification, object: s.window)
        try await s.until { AX.find("first", in: s.window) == nil }
        #expect(s.target.picked.isEmpty)
    }

    @Test func menuRowsTakeTheColourOfTheInputThatLastMovedTheHighlight() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.actions()
        let row = { (id: String) in AX.find(id, in: s.window) as? MenuList.Row }
        let entered = try #require(NSEvent.enterExitEvent(with: .mouseEntered, location: .zero, modifierFlags: [], timestamp: 0,
                                                          windowNumber: s.window.windowNumber, context: nil, eventNumber: 0,
                                                          trackingNumber: 0, userData: nil))
        s.key("\u{f701}", code: 125)
        try await s.until { row("first").map { AX.selected($0) } == true }
        #expect(row("first")?.fill == .selectionNav)
        try #require(row("group")).mouseEntered(with: entered)
        try await s.until { row("group").map { AX.selected($0) } == true }
        #expect(row("group")?.fill == .hoverRow)
        try #require(row("first")).mouseEntered(with: entered)
        try await s.until { row("first").map { AX.selected($0) } == true }
        #expect(row("first")?.fill == .hoverRow, "the pointer back on the row the keyboard chose")
    }

    @Test func destructiveActionsHaveOneTrailingSection() {
        let delete = MenuEntry(title: "Delete", icon: .trash, danger: true) {}
        let inspect = MenuEntry(title: "Inspect", icon: .info) {}
        let items = MenuEntry.grouped([.separator, delete, .separator, inspect, .separator, .separator])
        #expect(items.map(\.title) == ["Inspect", "", "Delete"])
        #expect(items[1].divider && !items[1].enabled)
    }

    @Test func actionsDrawTheirIconAndChoicesOnlyACheckWhenOn() {
        #expect(MenuEntry(title: "Copy", icon: .copy) {}.glyph == .copy)
        #expect(MenuEntry.choice(title: "On", checked: true) {}.glyph == .check)
        #expect(MenuEntry.choice(title: "Off", checked: false) {}.glyph == nil)
        #expect(MenuEntry.header("Group").glyph == nil)
        let source = NSMenu(title: "Table")
        source.addItem(ActionItem("Copy", icon: .copy, identifier: "copy") {})
        source.addItem(ActionItem("Off", checked: false, identifier: "off") {})
        source.addItem(ActionItem("On", checked: true, identifier: "on") {})
        #expect(MenuEntry.entries(source).map(\.glyph) == [.copy, nil, .check])
    }

    @Test func menuWidthFollowsTheWidestRowWithinBounds() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let width = { (title: String) in
            MenuList(title: "", entries: [MenuEntry(title: title, icon: .copy, shortcut: "⌘C") {}], selected: nil, hover: { _ in }, pick: { _ in })
                .size(theme).width
        }
        let (least, most) = (theme.spacing(6) * 5, theme.spacing(6) * 10)
        #expect(width("Copy") == least)
        #expect(width(String(repeating: "Long label ", count: 20)) == most)
        let natural = width("Copy the remote path to the clipboard")
        #expect(natural > least && natural < most)
    }

    @Test func menuKeyOpensFocusedContextActions() async throws {
        let s = try await Scene.make(keyboard: true)
        defer { s.close() }
        try await s.until { s.sink.window != nil }
        s.target.id = "keyboard"
        try await s.until { s.window.firstResponder !== s.sink }
        s.key("\u{f735}", code: 110)
        try await s.until { AX.find("key-action", in: s.window) != nil }
        AX.press(try #require(AX.find("key-action", in: s.window)))
        try await s.until { s.target.picked == ["key"] }
    }

    @Test func secondaryClickOpensContextActions() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.sink.window != nil && s.sink.bounds.width > 0 }
        let location = s.sink.convert(CGPoint(x: 50, y: 50), to: nil)
        let event = try #require(NSEvent.mouseEvent(with: .rightMouseDown, location: location, modifierFlags: [],
                                                   timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: s.window.windowNumber,
                                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        NSApp.sendEvent(event)
        try await s.until { AX.find("context", in: s.window) != nil }
        AX.press(try #require(AX.find("context", in: s.window)))
        try await s.until { s.target.picked == ["context"] }
    }

    @Test(arguments: [false, true]) func tablePresentsBoundActionsWithoutNativeTracking(keyboard: Bool) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.sink.window != nil }
        let table = MenuTableView(frame: s.sink.bounds)
        s.sink.addSubview(table)
        let source = NSMenu(title: "Table")
        source.autoenablesItems = false
        let item = source.addItem(withTitle: "Table", action: #selector(KeySink.choose(_:)), keyEquivalent: "t")
        item.target = s.sink
        item.identifier = .init("table-item")
        #expect(MenuEntry.entries(source).first?.shortcut == "⌘T")
        table.actionSource = source
        let event = try #require(NSEvent.mouseEvent(with: .rightMouseDown, location: table.convert(NSPoint.zero, to: nil),
                                                   modifierFlags: [], timestamp: 0, windowNumber: s.window.windowNumber,
                                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        if keyboard {
            table.addTableColumn(NSTableColumn(identifier: .init("test")))
            table.dataSource = s.sink
            table.reloadData()
            table.selectRowIndexes([0], byExtendingSelection: false)
            table.keyDown(with: try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [.shift, .function], timestamp: 0, windowNumber: s.window.windowNumber,
                context: nil, characters: "\u{f70d}", charactersIgnoringModifiers: "\u{f70d}", isARepeat: false, keyCode: 109
            )))
        } else {
            table.rightMouseDown(with: event)
        }
        try await s.until { AX.find("table-item", in: s.window) != nil }
        #expect(table.menu == nil)
        AX.press(try #require(AX.find("table-item", in: s.window)))
        try await s.until { s.sink.keys == ["Table"] && AX.find("table-item", in: s.window) == nil }
    }

    @Test func appKitActionsFlipAboveTheBottomEdgeAndKeepTheirTarget() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.sink.window != nil }
        s.sink.showActions([MenuEntry(title: "Test", icon: .copy, identifier: "appkit") { s.target.picked.append("test") }], title: "Test", at: CGPoint(x: 399, y: 1))
        try await s.until { AX.find("appkit", in: s.window) != nil }
        let row = try #require(AX.find("appkit", in: s.window) as? NSView)
        let frame = row.convert(row.bounds, to: nil)
        #expect(frame.minY > 1 && frame.maxX <= 400 && frame.width > 0)
        AX.press(row)
        try await s.until { s.target.picked == ["test"] && AX.find("appkit", in: s.window) == nil }
    }

    @Test func aNewTargetClosesTheList() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.openMenu()
        s.target.id = "b"
        try await s.until { !s.open }
        s.key("\r", code: 36)
        #expect(s.target.picked.isEmpty)
    }

    @Test func escapeClosesTheListAndNeverReachesTheTerminal() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.openMenu()
        #expect(s.window.firstResponder !== s.sink)
        s.key("\u{1b}", code: 53)
        try await s.until { !s.open }
        #expect(s.sink.keys.isEmpty)
        #expect(s.window.firstResponder === s.sink)
    }

    @Test func anotherViewTakingTheKeysClosesTheList() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.openMenu()
        #expect(s.window.makeFirstResponder(s.sink))
        try await s.until { !s.open }
    }
}
