// Hosted tests of host table gestures, keyboard actions and accessible status and usage updates.
// Queue drag and release before mouse-down so header tracking can consume them. When the host lacks a key
// window, fall back to the table window's first responder for Copy and use a private pasteboard.
// Keep the window in front because occlusion suspends usage refreshes.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct HostTableHostTests {
    private struct Presented {
        let fixture: Fixture
        let delegate: AppDelegate
        let stores: Stores
        let window: NSWindow
        let table: HostTableView
    }

    private func present(pasteboard: NSPasteboard.Name = .general) async throws -> Presented {
        let fixture = try await Fixture.make(Fixture.showcase)
        let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, pasteboard: pasteboard)
        let window = try #require(delegate.windowController?.window)
        try await fixture.waitUntil { (table(in: window)?.numberOfRows ?? 0) == stores.hosts.displayCount && stores.hosts.snapshot.total == Fixture.Showcase.total }
        return Presented(fixture: fixture, delegate: delegate, stores: stores, window: window, table: try #require(table(in: window)))
    }

    private func table(in window: NSWindow) -> HostTableView? {
        window.contentView?.layoutSubtreeIfNeeded()
        var stack = [window.contentView].compactMap { $0 }
        while let view = stack.popLast() {
            if let table = view as? HostTableView { return table }
            stack += view.subviews
        }
        return nil
    }

    private func row(of id: String, in table: HostTableView) -> Int? {
        let coordinator = table.delegate as? HostTable.Coordinator
        return (0..<table.numberOfRows).first { coordinator?.host(at: $0)?.id == id }
    }

    private func monitored() async throws -> (Presented, [String]) {
        let p = try await present()
        p.window.setContentSize(NSSize(width: 1500, height: 800))
        p.window.orderFrontRegardless()
        let ids = (0..<3).compactMap { p.stores.hosts.row(at: $0)?.id }
        try #require(ids.count == 3)
        #expect(p.fixture.app.mockMonitorHosts(count: 3) == 3)
        return (p, ids)
    }

    private func usage(_ column: String, of id: String, in table: HostTableView) -> UsageCell? {
        table.layoutSubtreeIfNeeded()
        let index = table.column(withIdentifier: NSUserInterfaceItemIdentifier(column))
        guard index >= 0, let row = row(of: id, in: table),
            let cell = table.view(atColumn: index, row: row, makeIfNecessary: false) as? UsageCell, cell.isAccessibilityElement()
        else { return nil }
        return cell
    }

    private func drag(_ header: NSTableHeaderView, from start: NSPoint, to end: NSPoint) {
        let window = header.window!
        let event = { (type: NSEvent.EventType, point: NSPoint) in
            NSEvent.mouseEvent(
                with: type, location: header.convert(point, to: nil), modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1
            )!
        }
        for step in 1...10 {
            let t = CGFloat(step) / 10
            NSApp.postEvent(event(.leftMouseDragged, NSPoint(x: start.x + (end.x - start.x) * t, y: start.y)), atStart: false)
        }
        NSApp.postEvent(event(.leftMouseUp, end), atStart: false)
        header.mouseDown(with: event(.leftMouseDown, start))
    }

    private func key(_ characters: String, keyCode: UInt16, modifiers: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: 0, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
        )!
    }

    private func item(in menu: NSMenu?, where matches: (NSMenuItem) -> Bool) -> NSMenuItem? {
        for entry in menu?.items ?? [] {
            if matches(entry) { return entry }
            if let found = item(in: entry.submenu, where: matches) { return found }
        }
        return nil
    }

    @Test func dragColumns() async throws {
        let p = try await present()
        defer { p.fixture.model.shutdown() }
        let settings = p.fixture.model.settings
        let header = try #require(p.table.headerView)
        let column = { (id: String) in p.table.column(withIdentifier: NSUserInterfaceItemIdentifier(id)) }
        let cpu = header.headerRect(ofColumn: column("cpu"))
        let host = header.headerRect(ofColumn: column("host"))
        drag(header, from: NSPoint(x: cpu.midX, y: cpu.midY), to: NSPoint(x: host.minX + 2, y: cpu.midY))
        try await p.fixture.waitUntil { settings.tables["hosts"]?.columns.prefix(3).map(\.id) == ["name", "cpu", "host"] }
        #expect(p.table.tableColumns.prefix(3).map(\.identifier.rawValue) == ["name", "cpu", "host"])

        let edge = header.headerRect(ofColumn: column("host"))
        let before = p.table.tableColumns[column("host")].width
        drag(header, from: NSPoint(x: edge.maxX - 1, y: edge.midY), to: NSPoint(x: edge.maxX + 59, y: edge.midY))
        let after = p.table.tableColumns[column("host")].width
        #expect(after > before)
        let scale = CGFloat(settings.theme.metrics.scale)
        try await p.fixture.waitUntil {
            settings.tables["hosts"]?.columns.first { $0.id == "host" }?.width == UInt32((after / scale).rounded())
        }
        withExtendedLifetime(p.delegate) {}
    }

    @Test func keyboard() async throws {
        let name = NSPasteboard.Name("rokan-test-\(UUID().uuidString)")
        let pasteboard = NSPasteboard(name: name)
        defer { pasteboard.releaseGlobally() }
        AX.enable(true)
        defer { AX.enable(false) }
        let p = try await present(pasteboard: name)
        defer { p.fixture.model.shutdown() }
        let hosts = p.stores.hosts
        let ids = Fixture.Showcase.hosts
        p.window.makeKeyAndOrderFront(nil)
        p.table.selectRowIndexes([try #require(row(of: ids[1], in: p.table))], byExtendingSelection: false)
        #expect(p.window.makeFirstResponder(p.table))
        #expect(p.window.firstResponder === p.table)
        let copy = try #require(item(in: NSApp.mainMenu) { $0.keyEquivalent == "c" && $0.keyEquivalentModifierMask == .command })
        #expect(copy.target == nil)
        let action = try #require(copy.action)
        #expect(NSApp.sendAction(action, to: NSApp.target(forAction: action, to: nil, from: copy) ?? p.window.firstResponder, from: copy))
        #expect(pasteboard.string(forType: .string) == hosts.address(id: ids[1]))

        p.window.sendEvent(key("\u{7f}", keyCode: 51))
        try await p.fixture.waitUntil { AX.find("host-delete-confirm", in: p.window.attachedSheet) != nil }
        #expect(hosts.snapshot.total == Fixture.Showcase.total)
        AX.press(try #require(AX.find("host-delete-confirm", in: p.window.attachedSheet)))
        try await p.fixture.waitUntil { hosts.snapshot.total == Fixture.Showcase.total - 1 && p.window.attachedSheet == nil }

        let table = try #require(table(in: p.window))
        table.selectRowIndexes([try #require(row(of: ids[0], in: table))], byExtendingSelection: false)
        #expect(p.window.makeFirstResponder(table))
        p.window.sendEvent(key("\r", keyCode: 36))
        try await p.fixture.waitUntil { p.fixture.model.page == .terminal && p.stores.sessions.snapshot.sessions.count == 1 }
        withExtendedLifetime(p.delegate) {}
    }

    @Test func statusAccessibilityFollowsLanguage() async throws {
        let p = try await present()
        defer { p.fixture.model.shutdown() }
        let coordinator = try #require(p.table.delegate as? HostTable.Coordinator)
        let statusColumn = ColumnState(id: "status", visible: true, userSet: true, width: nil)
        try await p.fixture.model.settings.setColumns(table: "hosts", columns: [statusColumn]).get()
        let id = { (name: String) in p.table.column(withIdentifier: NSUserInterfaceItemIdentifier(name)) }
        let statuses = {
            (0..<p.table.numberOfRows).compactMap { row -> (cell: StatusCell, host: HostRow)? in
                guard let cell = p.table.view(atColumn: id("status"), row: row, makeIfNecessary: false) as? StatusCell,
                      let host = coordinator.host(at: row) else { return nil }
                return (cell, host)
            }
        }
        try await p.fixture.waitUntil { !statuses().isEmpty }
        #expect(statuses().allSatisfy { $0.cell.accessibilityLabel() == $0.host.statusText })
        let host = try #require(statuses().first?.host)
        let reused = StatusCell()
        reused.show(host, theme: p.fixture.model.settings.theme)
        #expect(reused.accessibilityLabel() == host.statusText)
        try await p.fixture.speaking("zh-Hans") {
            try await p.fixture.waitUntil {
                p.table.layoutSubtreeIfNeeded()
                return Labels.shared.language == "zh-Hans" && !statuses().isEmpty
                    && statuses().allSatisfy { $0.cell.accessibilityLabel() == $0.host.statusText }
            }
            let translated = try #require(statuses().first?.host)
            #expect(translated.statusText != host.statusText)
            reused.show(translated, theme: p.fixture.model.settings.theme)
            #expect(reused.accessibilityLabel() == translated.statusText)
        }
        withExtendedLifetime(p.delegate) {}
    }

    @Test func seededHostsShowUsageInTheTable() async throws {
        let (p, ids) = try await monitored()
        defer { p.fixture.model.shutdown() }
        let outside = try #require(p.stores.hosts.row(at: 3)?.id)
        let value = { (id: String) in usage("cpu", of: id, in: p.table).map(AX.value) }
        try await p.fixture.waitUntil(seconds: 8) { value(ids[0])?.contains(/^\d+%/) == true }
        #expect(value(outside) == "")
        withExtendedLifetime(p.delegate) {}
    }

    @Test func aDiskAlertIsSpokenInTheTable() async throws {
        let (p, ids) = try await monitored()
        defer { p.fixture.model.shutdown() }
        let alert = L("ui-monitor-alert")
        let value = { usage("disk", of: ids[0], in: p.table).map(AX.value) }
        try await p.fixture.waitUntil(seconds: 8) { value()?.contains(/^\d+%/) == true }
        #expect(value()?.hasSuffix(alert) == false)
        try await p.stores.monitor.setLimit(.disk, percent: 50)
        try await p.fixture.waitUntil(seconds: 8) { value()?.hasSuffix(", \(alert)") == true }
        withExtendedLifetime(p.delegate) {}
    }

    @Test func usageKeepsTheSelection() async throws {
        let (p, ids) = try await monitored()
        defer { p.fixture.model.shutdown() }
        let coordinator = try #require(p.table.delegate as? HostTable.Coordinator)
        let probe = try #require(p.delegate.windowController).state.hostTable
        let row = try #require(row(of: ids[1], in: p.table))
        p.table.selectRowIndexes([row], byExtendingSelection: false)
        #expect(coordinator.selection.map(\.id) == [ids[1]])
        let changed = Box(0)
        probe.onUsage = { if $0 > 0 { changed.value += 1 } }
        defer { probe.onUsage = nil }
        try await p.fixture.waitUntil(seconds: 8) { changed.value >= 2 }
        #expect(p.table.selectedRowIndexes == [row])
        #expect(coordinator.selection.map(\.id) == [ids[1]])
        #expect(coordinator.host(at: p.table.selectedRow)?.id == ids[1])
        withExtendedLifetime(p.delegate) {}
    }
}
