// Hosted tests of forwarding controls, sheet focus and menus under live traffic.
// Run-loop turns can share a frame. Wait for display ticks when SwiftUI moves focus or replaces shortcuts.
// Reopening during dismissal can leave focus in a second, invisible sheet when the app is active.
// AppKit rebuilds the key loop on Tab. Check filter access after navigation starts.
// Send right-clicks directly for inactive runs.
@testable import Rokan
import AppKit
import QuartzCore
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct ForwardsHostTests {
    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow

        static func make() async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 1500, height: 800))
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return Scene(fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window)
        }

        var forwards: ForwardsStore { stores.forwards }

        func open() async throws -> ForwardTableView {
            try await fixture.waitUntil { AX.find("nav-forwards", in: window) != nil }
            AX.press(try #require(AX.find("nav-forwards", in: window)))
            try await fixture.waitUntil { fixture.model.page == .forwards && (table()?.numberOfRows ?? 0) == 12 }
            let state = controller.state
            let fixed = forwards.snapshot.columns.filter { $0.priority == 0 }.reduce(0) { $0 + $1.defaultWidth }
            let minimum = CGFloat(fixed) * CGFloat(fixture.model.settings.theme.metrics.scale)
            try await fixture.waitUntil { (state.centerMin["forwards"] ?? 0) > minimum && state.dockAuto["forwards"] == [] }
            return try #require(table())
        }

        func table() -> ForwardTableView? {
            window.contentView?.layoutSubtreeIfNeeded()
            var stack = [window.contentView].compactMap { $0 }
            while let view = stack.popLast() {
                if let table = view as? ForwardTableView { return table }
                stack += view.subviews
            }
            return nil
        }

        func coordinator(_ table: ForwardTableView) throws -> ForwardTable.Coordinator {
            try #require(table.delegate as? ForwardTable.Coordinator)
        }

        func row(of id: String, in table: ForwardTableView) throws -> Int {
            let coordinator = try coordinator(table)
            return try #require((0..<table.numberOfRows).first { coordinator.forward(at: $0)?.id == id })
        }

        func cell<Cell: NSView>(_ column: String, of id: String, in table: ForwardTableView) throws -> Cell {
            let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
            return try #require(table.view(atColumn: index, row: try row(of: id, in: table), makeIfNecessary: false) as? Cell)
        }

        func state(_ id: String) -> ForwardState? {
            forwards.snapshot.rows.first { $0.id == id }?.state
        }
    }

    private func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = [], in window: NSWindow) {
        window.send(characters, keyCode: keyCode, modifiers: modifiers, menu: false)
    }

    private func mouse(_ type: NSEvent.EventType, at point: NSPoint, in window: NSWindow) -> NSEvent {
        NSEvent.mouseEvent(
            with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1,
            pressure: type == .leftMouseUp ? 0 : 1
        )!
    }

    private func click(_ view: NSView) {
        let window = view.window!
        let point = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
        NSApp.postEvent(mouse(.leftMouseUp, at: point, in: window), atStart: false)
        window.sendEvent(mouse(.leftMouseDown, at: point, in: window))
    }

    private func textField(at frame: NSRect, in window: NSWindow) -> NSTextField? {
        var stack = [window.contentView].compactMap { $0 }
        while let view = stack.popLast() {
            if let field = view as? NSTextField, field.isEditable,
               frame.insetBy(dx: -2, dy: -2).contains(window.convertToScreen(field.convert(field.bounds, to: nil))) { return field }
            stack += view.subviews
        }
        return nil
    }

    private func focused(_ id: String, in window: NSWindow) -> Bool {
        guard let editor = window.firstResponder as? NSTextView, let field = AX.find(id, in: window) else { return false }
        return AX.frame(field).insetBy(dx: -2, dy: -2).contains(window.convertToScreen(editor.convert(editor.bounds, to: nil)))
    }

    private func descendant<View: NSView>(_ type: View.Type, in root: NSView?) -> View? {
        var stack = [root].compactMap { $0 }
        while !stack.isEmpty {
            let view = stack.removeFirst()
            if let match = view as? View { return match }
            stack += view.subviews
        }
        return nil
    }

    private func keyLoop(in window: NSWindow) -> [NSRect] {
        var found: [NSRect] = []
        var view = window.contentView?.nextKeyView
        while let current = view, current !== window.contentView, found.count < 500 {
            found.append(window.convertToScreen(current.convert(current.bounds, to: nil)))
            view = current.nextKeyView
        }
        return found
    }

    private func drain() async {
        await withCheckedContinuation { continuation in DispatchQueue.main.async { continuation.resume() } }
    }

    @Test func forwardSheetFocusAndKeys() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.open()
        let host = Fixture.Showcase.hosts[0]
        let opened = { () async throws -> NSWindow in
            AX.press(try await s.element("forwards-new"))
            try await s.until { s.window.attachedSheet != nil && s.forwards.editing != nil }
            let sheet = try #require(s.window.attachedSheet)
            try await s.until { self.focused("forward-name", in: sheet) }
            try await s.frames(2, in: sheet)
            return sheet
        }
        let fill = { (sheet: NSWindow, digit: String, keyCode: UInt16, port: String) in
            self.key(digit, keyCode: keyCode, in: sheet)
            try await s.until { s.forwards.editing?.input.name == digit }
            var input = try #require(s.forwards.editing?.input)
            input.connection = host
            input.port = port
            input.targetHost = "127.0.0.1"
            input.targetPort = port
            s.forwards.update(input)
        }
        func closed(_ at: SourceLocation = #_sourceLocation) async throws {
            try await s.until({ s.window.attachedSheet == nil && s.forwards.editing == nil }, sourceLocation: at)
            try await s.frames(2, in: s.window, sourceLocation: at)
        }

        key("\u{1b}", keyCode: 53, in: try await opened())
        try await closed()
        #expect(s.forwards.snapshot.total == 8)

        let first = try await opened()
        try await fill(first, "1", 18, "18081")
        key("\r", keyCode: 36, in: first)
        try await closed()
        try await s.until { s.forwards.snapshot.total == 9 && s.forwards.snapshot.rows.contains { $0.name == "1" } }

        let second = try await opened()
        try await fill(second, "2", 19, "18082")
        key("s", keyCode: 1, modifiers: .command, in: second)
        try await closed()
        try await s.until { s.forwards.snapshot.total == 10 && s.forwards.snapshot.rows.contains { $0.name == "2" } }

        s.forwards.selection = nil
        let sheet = try await opened()
        #expect(s.forwards.editing?.input.connection == "")
        AX.press(try await s.element("forward-bind", in: sheet))
        _ = try await s.element("forward-bind-::1", in: sheet)
        try await s.until { !(sheet.firstResponder is NSTextView) }
        try await s.frames(2, in: sheet)
        key("\u{1b}", keyCode: 53, in: sheet)
        try await s.until { AX.find("forward-bind-::1", in: sheet) == nil }
        await drain()
        #expect(s.window.attachedSheet === sheet)
        #expect(s.forwards.editing != nil)

        let name = try #require(textField(at: AX.frame(try await s.element("forward-name", in: sheet)), in: sheet))
        #expect(sheet.makeFirstResponder(name))
        try await s.until { self.focused("forward-name", in: sheet) }
        AX.press(try await s.element("forward-host", in: sheet))
        _ = try await s.element("forward-host-\(host)", in: sheet)
        try await s.until { !(sheet.firstResponder is NSTextView) }
        try await s.frames(2, in: sheet)
        key("\r", keyCode: 36, in: sheet.childWindows?.first ?? sheet)
        try await s.until { AX.find("forward-host-\(host)", in: sheet) == nil }
        await drain()
        #expect(s.window.attachedSheet === sheet)
        #expect(s.forwards.editing?.input.connection == "")
        #expect(s.forwards.snapshot.total == 10)

        try await s.frames(2, in: sheet)
        key("\u{1b}", keyCode: 53, in: sheet)
        try await closed()
    }

    @Test func forwardSheetStacksOverTheEditor() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let f = Fixture.Showcase.forwards
        try await s.until { !s.forwards.snapshot.loading }
        _ = await s.fixture.model.settings.setEditorAdvanced(true)
        try await s.stores.editor.open(id: Fixture.Showcase.hosts[0], group: nil).get()
        s.controller.state.sheet = .editor
        try await s.until { s.window.attachedSheet != nil }
        let editor = try #require(s.window.attachedSheet)
        s.stores.editor.setText(field: .notes, value: "1")

        let content = try #require(editor.contentView)
        let local = { (element: NSObject) in content.convert(editor.convertFromScreen(AX.frame(element)), from: nil) }
        AX.press(try await s.element("editor-section-forwards", in: editor))
        let section = try await s.element("editor-forwards", in: editor)
        let scroll = try #require(descendant(NSScrollView.self, in: content))
        let document = try #require(scroll.documentView)
        document.scrollToVisible(document.convert(editor.convertFromScreen(AX.frame(section)), from: nil))
        let last = try await s.element("editor-forward-\(f[1])", in: editor)
        try await s.until { local(last).maxY < scroll.frame.maxY }
        let toggle = try await s.element("editor-forward-auto-\(f[0])", in: editor)
        let title = try #require(AX.children(section).first { AX.get($0, "accessibilityRole") as? String == "AXHeading" })
        let top = f.prefix(2).compactMap { AX.find("editor-forward-\($0)", in: editor) }.map { local($0).minY }.min() ?? 0
        let band = NSRect(x: local(section).minX, y: local(title).maxY, width: local(section).width, height: top - local(title).maxY)
        #expect(band.height > 0)
        let image = try #require(content.bitmapImageRepForCachingDisplay(in: content.bounds))
        content.cacheDisplay(in: content.bounds, to: image)
        let scale = CGFloat(image.pixelsWide) / content.bounds.width
        let pixel = { (x: CGFloat, y: CGFloat) -> [CGFloat] in
            let color = image.colorAt(x: Int(x * scale), y: Int(y * scale))?.usingColorSpace(.sRGB)
            return [color?.redComponent ?? 0, color?.greenComponent ?? 0, color?.blueComponent ?? 0]
        }
        let background = pixel(band.minX + 1, band.midY)
        let inked = stride(from: band.minX, to: band.maxX, by: 0.5).filter { x in
            stride(from: band.minY, to: band.maxY, by: 0.5).contains { y in
                zip(pixel(x, y), background).map { abs($0 - $1) }.reduce(0, +) > 0.3
            }
        }
        let switchFrame = local(toggle)
        #expect(!inked.isEmpty)
        #expect(abs((inked.max() ?? 0) - switchFrame.maxX) <= 2)
        #expect((inked.min() ?? .infinity) < switchFrame.minX)

        AX.press(try await s.element("editor-forward-add", in: editor))
        try await s.until { editor.attachedSheet != nil && s.forwards.editing?.origin == .editor }
        let forward = try #require(editor.attachedSheet)
        _ = try await s.element("forward-sheet", in: forward)
        #expect(s.window.attachedSheet === editor)
        #expect(s.forwards.editing?.lockedHost == true)

        key("\u{1b}", keyCode: 53, in: forward)
        try await s.until { editor.attachedSheet == nil && s.forwards.editing == nil }
        await drain()
        #expect(s.window.attachedSheet === editor)
        #expect(s.controller.state.sheet == .editor)
        #expect(s.stores.editor.snapshot.open)
        #expect(s.stores.editor.snapshot.notes == "1")
        #expect(s.stores.editor.snapshot.dirty)
        s.stores.editor.close()
        s.controller.state.sheet = nil
        try await s.until { s.window.attachedSheet == nil }
    }

    @Test func promptAppearsOverTheForwardsPage() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try await s.open()
        let id = Fixture.Showcase.forwards[0]
        let presenter = try #require(s.delegate.promptPresenter)
        s.fixture.app.mockPromptNext(prompt: .password)
        let cell: ForwardToggleCell = try s.cell("toggle", of: id, in: table)
        click(try #require(cell.hosting))
        try await s.until { presenter.sheet?.sheetParent === s.window && s.state(id) == .starting }
        let status = { () throws -> NSTextField in
            let cell: ForwardStatusCell = try s.cell("status", of: id, in: table)
            return cell.label
        }
        let row = { s.forwards.snapshot.rows.first { $0.id == id } }
        try await s.until { (try? status().stringValue) == row()?.status }
        let starting = try status().stringValue
        #expect(!starting.isEmpty)
        let spinner: ForwardToggleCell = try s.cell("toggle", of: id, in: table)
        #expect(spinner.spinning)

        key("\u{1b}", keyCode: 53, in: try #require(presenter.sheet))
        try await s.until { presenter.sheet == nil && s.window.attachedSheet == nil && s.state(id) == .stopped }
        try await s.until { (try? status().stringValue) == row()?.status }
        #expect(try status().stringValue != starting)

        await s.forwards.start(id)
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .gaveUp))
        try await s.until { s.state(id) == .failed }
        let failure = try #require(row()?.status)
        #expect(!failure.isEmpty)
        try await s.until { (try? status().stringValue) == failure }
        let failed = try status()
        #expect(failed.stringValue != starting)
        #expect(failed.toolTip == nil)
        #expect(failed.accessibilityHelp() == failure)
    }

    @Test func contextMenuSurvivesTraffic() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try await s.open()
        let f = Fixture.Showcase.forwards
        await s.forwards.start(f[0])
        try await s.until { s.state(f[0]) == .running }
        table.selectRowIndexes([try s.row(of: f[3], in: table)], byExtendingSelection: false)
        try await s.until { s.forwards.selection == f[3] }
        let coordinator = try s.coordinator(table)
        let index = try s.row(of: f[0], in: table)
        table.scrollRowToVisible(index)
        let rect = table.rect(ofRow: index)
        let point = table.convert(NSPoint(x: rect.minX + 80, y: rect.midY), to: nil)
        table.rightMouseDown(with: mouse(.rightMouseDown, at: point, in: s.window))
        try await surviveTraffic(s, table: table, coordinator: coordinator, clicked: index)
    }

    @Test func moreMenuSurvivesTraffic() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try await s.open()
        let f = Fixture.Showcase.forwards
        await s.forwards.start(f[0])
        try await s.until { s.state(f[0]) == .running }
        table.selectRowIndexes([try s.row(of: f[3], in: table)], byExtendingSelection: false)
        try await s.until { s.forwards.selection == f[3] }
        let coordinator = try s.coordinator(table)
        let actions: ForwardActionsCell = try s.cell("actions", of: f[0], in: table)
        actions.more.performClick(nil)
        try await surviveTraffic(s, table: table, coordinator: coordinator)
    }

    private func surviveTraffic(
        _ s: Scene, table: ForwardTableView, coordinator: ForwardTable.Coordinator, clicked: Int? = nil
    ) async throws {
        let id = Fixture.Showcase.forwards[0]
        try await s.until { !s.window.menuRows.isEmpty }
        let menu = try #require(s.window.actionMenu)
        let items = s.window.menuRows
        #expect(items.contains { AX.identifier($0) == "forward-action-stop" })
        let selected = table.selectedRow
        let origin = try #require(table.enclosingScrollView).contentView.bounds.origin
        let reloads = coordinator.reloads
        let refreshed = Box<[String]>([])
        coordinator.probe = { if case .refreshed(let row) = $0 { refreshed.value.append(row) } }
        defer { coordinator.probe = nil }
        let before = s.forwards.snapshot.rows.first { $0.id == id }
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .traffic(open: 2, total: 9, sent: 4096, received: 8192)))
        try await s.until { refreshed.value.contains(id) && s.forwards.snapshot.rows.first { $0.id == id } != before }
        await drain()
        #expect(s.window.actionMenu === menu)
        #expect(refreshed.value.allSatisfy { $0 == id })
        #expect(coordinator.reloads == reloads)
        #expect(s.window.menuRows == items)
        #expect(table.selectedRow == selected)
        #expect(table.enclosingScrollView?.contentView.bounds.origin == origin)
        #expect(s.forwards.selection == Fixture.Showcase.forwards[3])
        if let clicked { #expect(table.clickedRow == clicked) }
        let others = s.forwards.snapshot.rows.filter { $0.id != id }
        AX.press(try #require(s.window.menuRows.first { AX.identifier($0) == "forward-action-stop" }))
        try await s.until { s.window.actionMenu == nil && s.state(id) == .stopped }
        #expect(s.forwards.selection == Fixture.Showcase.forwards[3])
        for row in others { #expect(s.state(row.id) == row.state) }
    }

    @Test func reopeningTheSidebarRestoresKeyboardAccessToFilters() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        _ = try await s.open()
        await s.controller.state.toggleDock(.leading, page: .forwards, settings: s.fixture.model.settings)
        let window = s.window
        try await s.until { AX.find("dock-leading", in: window) == nil }
        #expect(AX.find("forwards-kind-local", in: window) == nil)
        AX.press(try await s.element("layout-toggle-leading"))
        let ids = ["forwards-kind-local", "forwards-kind-remote", "forwards-kind-dynamic", "forwards-host-\(Fixture.Showcase.hosts[0])"]
        try await s.until { ids.allSatisfy { AX.find($0, in: window) != nil } }
        let missing = {
            let loop = self.keyLoop(in: window)
            return ids.compactMap { AX.frame($0, in: window) }.filter { row in
                !loop.contains { abs($0.minY - row.minY) < 1 && abs($0.height - row.height) < 1 }
            }
        }
        try? await s.until { missing().isEmpty }
        #expect(missing() == [])
    }
}
