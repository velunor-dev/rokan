// Hosted tests of process listings, menus and signal confirmation use scripted mock replies.
// Keep the window in front because occlusion suspends refreshes. CPU needs two listings, so the wait must
// exceed a polling interval.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct ProcessesHostTests {
    static let listing = 12

    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow

        static let host = Fixture.Showcase.hosts[0]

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
            window.orderFrontRegardless()
            let scene = Scene(fixture: fixture, stores: stores, delegate: delegate, controller: controller, window: window)
            try await scene.until { stores.hosts.snapshot.total == Fixture.Showcase.total }
            #expect(fixture.app.mockMonitor(connection: host, mode: .demo))
            let session = stores.sessions.connect(connection: host)
            try await scene.until { stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected }
            fixture.model.page = .terminal
            try await scene.until { controller.state.dockAuto["terminal"] == [] && AX.find("monitor-panel", in: window) != nil }
            AX.press(try await scene.element("dock-tab-processes"))
            try await scene.until(seconds: listing) { stores.processes.snapshot.status == .live && scene.table()?.numberOfRows == 13 }
            return scene
        }

        var processes: ProcessesStore { stores.processes }

        var waitView: NSView? { window.contentView }

        func views<View: NSView>(_ type: View.Type, in root: NSView? = nil) -> [View] {
            var found: [View] = []
            var stack = [root ?? window.contentView].compactMap { $0 }
            while let view = stack.popLast() {
                if let match = view as? View { found.append(match) }
                stack += view.subviews
            }
            return found
        }

        func table() -> ProcessTableView? { views(ProcessTableView.self).first }

        var coordinator: ProcessTable.Coordinator? { table()?.delegate as? ProcessTable.Coordinator }

        func displayed() -> [String] {
            guard let table = table(), let coordinator else { return [] }
            return (0..<table.numberOfRows).compactMap { coordinator.row(at: $0)?.id }
        }

        func row(named name: String) throws -> ProcessRow {
            try #require(processes.allRows.first { $0.name == name })
        }

        func menu(
            on id: String, open: @escaping @MainActor (ProcessTableView, Int) -> Void, _ use: @MainActor ([NSView]) async throws -> Void
        ) async throws {
            let table = try #require(table())
            let row = try #require(displayed().firstIndex(of: id))
            open(table, row)
            try await until { !window.menuRows.isEmpty }
            try await use(window.menuRows)
            try await until { window.actionMenu == nil }
        }

        func rightClick(_ id: String, _ use: @MainActor ([NSView]) async throws -> Void) async throws {
            let window = window
            try await menu(on: id, open: { table, row in
                let rect = table.rect(ofRow: row)
                table.rightMouseDown(with: ProcessesHostTests.mouse(.rightMouseDown, at: table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), in: window))
            }, use)
        }

        func choose(_ index: Int, on id: String) async throws -> NSWindow {
            try await rightClick(id) { menu in
                #expect(menu.map(AX.name) == [L("ui-processes-end"), L("ui-processes-kill")])
                AX.press(menu[index])
            }
            try await until { AX.find(index == 0 ? "processes-end-confirm" : "processes-kill-confirm", in: window.attachedSheet) != nil }
            return try #require(window.attachedSheet)
        }

        func answer(_ sheet: NSWindow, _ button: String) async throws {
            AX.press(try #require(AX.find(button, in: sheet)))
            try await until { window.attachedSheet == nil && !controller.state.processesPending }
        }

        func texts(_ sheet: NSWindow) -> String {
            AX.texts(in: sheet).joined(separator: "\n")
        }
    }

    static func mouse(_ type: NSEvent.EventType, at point: NSPoint, in window: NSWindow) -> NSEvent {
        NSEvent.mouseEvent(
            with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
        )!
    }

    @Test func endAsksAndCancelSendsNothing() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let redis = try s.row(named: "redis-server")
        let sheet = try await s.choose(0, on: redis.id)
        let texts = s.texts(sheet)
        #expect(texts.contains("redis-server"))
        #expect(texts.contains("PID \(redis.pid)"))
        #expect(texts.contains(redis.user))
        let confirm = try #require(AX.find("processes-end-confirm", in: sheet))
        #expect(AX.name(confirm) == L("ui-processes-end"))
        try await s.answer(sheet, "processes-end-cancel")
        #expect(s.calls(MockCall.monitorSignal) == 0)
        #expect(s.processes.allRows.contains { $0.id == redis.id })
    }

    @Test func endConfirmedRemovesExactlyThatRow() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let redis = try s.row(named: "redis-server")
        let before = Set(s.processes.allRows.map(\.pid))
        let revision = s.processes.snapshot.revision
        try await s.answer(try await s.choose(0, on: redis.id), "processes-end-confirm")
        try await s.until { s.calls(MockCall.monitorSignal) == 1 }
        try await s.until(seconds: Self.listing) {
            s.processes.snapshot.revision > revision && !s.processes.allRows.contains { $0.pid == redis.pid }
        }
        #expect(Set(s.processes.allRows.map(\.pid)) == before.subtracting([redis.pid]))
        #expect(s.calls(MockCall.monitorSignal) == 1)
        #expect(AX.find("processes-result", in: s.window) == nil)
    }

    @Test func aDeniedSignalShowsInTheHeader() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(s.fixture.app.mockSignalAnswer(connection: Scene.host, answer: .denied))
        let redis = try s.row(named: "redis-server")
        try await s.answer(try await s.choose(0, on: redis.id), "processes-end-confirm")
        try await s.until { s.value("processes-result") == "The host did not allow ending this process" }
        #expect(s.processes.allRows.contains { $0.id == redis.id })
        #expect(s.calls(MockCall.monitorSignal) == 1)
    }

    @Test func theMenuSurvivesAListing() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let table = try #require(s.table())
        let (a, b) = (try s.row(named: "redis-server"), try s.row(named: "app-web"))
        table.selectRowIndexes([try #require(s.displayed().firstIndex(of: a.id))], byExtendingSelection: false)
        try await s.rightClick(b.id) { menu in
            #expect(s.window.menuRows == menu)
            let revision = s.processes.snapshot.revision
            try await s.until(seconds: Self.listing) { s.processes.snapshot.revision > revision }
            try await s.until { s.coordinator?.rows === s.processes.rows }
            #expect(s.window.menuRows == menu, "closed by the listing")
            #expect(menu.count == 2)
            AX.press(menu[0])
        }
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        #expect(s.texts(sheet).contains("PID \(b.pid)"))
        try await s.answer(sheet, "processes-end-cancel")
        #expect(s.calls(MockCall.monitorSignal) == 0)
    }

    @Test func voiceOverCanOpenTheRowMenu() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let redis = try s.row(named: "redis-server")
        try await s.menu(on: redis.id, open: { table, row in
            let view = table.rowView(atRow: row, makeIfNecessary: false) as? ProcessRowView
            #expect(view?.accessibilityPerformShowMenu() == true)
        }) { menu in
            #expect(menu.map(AX.name) == [L("ui-processes-end"), L("ui-processes-kill")])
            s.window.send("\u{1b}", keyCode: 53, menu: false)
        }
        #expect(s.processes.selection == redis.id)
    }

    @Test func tooManyKeepsRowsAndSaysSo() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(s.fixture.app.mockProcesses(connection: Scene.host, mode: .tooMany))
        try await s.until(seconds: Self.listing) { s.processes.snapshot.status == .stale }
        try await s.until { s.value("processes-stale") == "Too many processes to list" }
        #expect(s.table()?.numberOfRows == 13)
        let table = try #require(s.table())
        let rect = table.rect(ofRow: 3)
        let event = Self.mouse(.rightMouseDown, at: table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), in: s.window)
        #expect(table.contextItems(for: event) == nil)
    }

    @Test func eitherPanelKeepsTheListingsWhileTheOtherHides() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let inBottom = { AX.find("dock-bottom", in: s.window).map { AX.all(in: $0).contains { AX.identifier($0) == "processes-panel" } } == true }
        let trailing = try #require(AX.find("layout-toggle-trailing", in: s.window))
        #expect(AX.perform(L("ui-dock-move-bottom"), on: try await s.element("dock-tab-processes")))
        try await s.until { inBottom() && AX.find("monitor-panel", in: s.window) != nil }
        AX.press(trailing)
        try await s.until { AX.find("monitor-panel", in: s.window) == nil && inBottom() }
        let calls = s.calls(MockCall.monitorProcesses)
        try await s.until(seconds: Self.listing) {
            s.calls(MockCall.monitorProcesses) > calls && s.processes.snapshot.status == .live && s.table()?.numberOfRows == 13
        }

        AX.press(try await s.element("dock-bottom-collapse"))
        try await s.until { s.processes.snapshot.status == .idle && AX.find("processes-panel", in: s.window) == nil }
        let idle = s.calls(MockCall.monitorProcesses)
        try await Task.sleep(for: .seconds(6))
        #expect(s.calls(MockCall.monitorProcesses) == idle)
        AX.press(trailing)
        try await s.until(seconds: Self.listing) {
            s.calls(MockCall.monitorProcesses) > idle && s.processes.snapshot.status == .live && AX.find("monitor-panel", in: s.window) != nil
        }
    }
}
