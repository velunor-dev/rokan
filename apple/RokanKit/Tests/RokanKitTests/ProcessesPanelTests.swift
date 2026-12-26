// Tests process panel presentation, filtering and watch lifetime. Mount the replacement before removing
// the old panel to simulate overlapping ownership during a dock move.
import AppKit
import Foundation
import Observation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Observable private final class Mounts {
    var panels: [Int] = [0]
    var appeared = 0
    var disappeared = 0
}

private struct Mounted: View {
    let mounts: Mounts

    var body: some View {
        VStack(spacing: 0) {
            ForEach(mounts.panels, id: \.self) { _ in
                ProcessesPanel()
                    .onAppear { mounts.appeared += 1 }
                    .onDisappear { mounts.disappeared += 1 }
            }
        }
    }
}

@MainActor private struct Scene: HostedScene {
    let fixture: Fixture
    let sessions: SessionsStore
    let monitor: MonitorRig
    let rig: ProcessesRig
    let window: WindowState
    let mounts: Mounts
    let hosting: NSView
    let frame: NSWindow

    static let a = Fixture.Showcase.hosts[0]
    static let rows = ["a1", "a2", "a3"].map { processRow($0) }

    static func make(local: Bool = false, width: CGFloat = 320) async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.showcase)
        let sessions = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        _ = local ? sessions.openLocal() : sessions.connect(connection: a)
        let monitor = MonitorRig()
        let rig = ProcessesRig()
        rig.stub.script { $0.state = listing(a, .live, rows) }
        let window = WindowState()
        let mounts = Mounts()
        let root = Mounted(mounts: mounts)
            .environment(fixture.model.settings).environment(window).environment(sessions).environment(monitor.store)
            .environment(rig.store)
        let hosting = NSHostingView(rootView: AnyView(root))
        hosting.sizingOptions = []
        let frame = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: 600), styleMask: [.borderless], backing: .buffered, defer: false
        )
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        let scene = Scene(
            fixture: fixture, sessions: sessions, monitor: monitor, rig: rig, window: window, mounts: mounts, hosting: hosting,
            frame: frame
        )
        try await scene.until { mounts.appeared == 1 }
        return scene
    }

    func close() { fixture.close(frame) }

    var store: ProcessesStore { rig.store }

    var content: ProcessesPanel.Content {
        let focused = sessions.focusedSession?.target
        let target = MonitorFollow.target(focused: focused, enabled: monitor.store.enabled, visible: window.visible, localId: monitor.store.localId)
        return ProcessesPanel.content(focused: focused, target: target, enabled: monitor.store.enabled, snapshot: store.snapshot)
    }

    var watches: [String] { rig.stub.watches }

    func views<View: NSView>(_ type: View.Type) -> [View] {
        Self.descendants(of: hosting).compactMap { $0 as? View }
    }

    var field: NSTextField? {
        views(NSTextField.self).first { $0.accessibilityIdentifier() == "processes-filter" }
    }

    var table: ProcessTableView? { views(ProcessTableView.self).first }

    func monitoring(_ enabled: Bool) {
        monitor.stub.script { $0.state.enabled = enabled }
        monitor.notify(.settings)
    }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}

@MainActor @Suite(.serialized) struct ProcessesPanelTests {
    private let ssh = SessionTarget.ssh(connection: "c", name: "web")

    private func content(_ snapshot: ProcessListing, focused: SessionTarget? = .ssh(connection: "c", name: "web"))
        -> ProcessesPanel.Content
    {
        ProcessesPanel.content(focused: focused, target: "c", enabled: true, snapshot: snapshot.header)
    }

    @Test func aLocalTerminalWatchesLocalProcesses() async throws {
        let s = try await Scene.make(local: true)
        defer { s.close() }
        try await s.until { s.watches == ["watch \(s.monitor.store.localId)"] }
        #expect(ProcessesPanel.content(focused: nil, target: nil, enabled: true, snapshot: listing(nil, .idle, []).header) == .none)
    }

    @Test func monitoringOffShowsTurnOnAndUnwatches() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.watches == ["watch \(Scene.a)"] }
        s.monitoring(false)
        #expect(s.content == .off)
        try await s.until { s.watches == ["watch \(Scene.a)", "unwatch"] }
    }

    @Test func aFailedTurnOnShowsAboveTheContent() {
        #expect(ProcessesPanel.failure(.off, error: "failed") == nil)
        #expect(ProcessesPanel.failure(.busy(""), error: "failed") == "failed")
        #expect(ProcessesPanel.failure(.table, error: "failed") == "failed")
        #expect(ProcessesPanel.failure(.table, error: nil) == nil)
    }

    @Test func turningOnWatches() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.monitoring(false)
        try await s.until { s.watches.last == "unwatch" }
        let stub = s.monitor.stub
        stub.script { $0.saves = [{ stub.script { $0.state.enabled = true } }] }
        MonitorPanel.turnOn(s.monitor.store, status: PickStatus())
        try await s.until { s.watches == ["watch \(Scene.a)", "unwatch", "watch \(Scene.a)"] }
        #expect(stub.calls.contains("setEnabled true"))
    }

    @Test func aSnapshotOfAnotherConnectionHidesItsContent() {
        #expect(content(listing("d", .live, Scene.rows)) == .sentence(""))
        #expect(content(listing(nil, .idle, [])) == .sentence(""))
        #expect(content(listing("d", .needsAgent, [], note: "agent")) == .sentence(""))
        #expect(content(listing("c", .needsAgent, [], note: "agent")) == .agent("agent", connection: "c"))
    }

    @Test func liveShowsTheCountAndTheTable() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(s.content == .table)
        #expect(ProcessesPanel.lead(s.store.snapshot, held: false, status: PickStatus()) == .count("Processes 3"))
        try await s.until { s.table?.numberOfRows == 3 }
    }

    @Test func aStaleListKeepsRowsWithoutActions() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.table?.numberOfRows == 3 }
        s.rig.show(listing(Scene.a, .stale, Scene.rows, revision: 2, note: "Too many processes to list"))
        #expect(s.content == .table)
        try await s.until { s.table?.numberOfRows == 3 }
        let table = try #require(s.table)
        let rect = table.rect(ofRow: 1)
        let event = try #require(
            NSEvent.mouseEvent(
                with: .rightMouseDown, location: table.convert(NSPoint(x: rect.midX, y: rect.midY), to: nil), modifierFlags: [],
                timestamp: 0, windowNumber: s.frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )
        )
        #expect(table.contextItems(for: event) == nil)
        #expect(s.rig.stub.calls.contains("menu a2"))
    }

    @Test func aResultAndAStaleNoteBothShow() {
        let status = PickStatus()
        status.fail("The server did not allow ending this process")
        let stale = listing("c", .stale, Scene.rows, note: "Too many processes to list")
        #expect(content(stale) == .table)
        #expect(ProcessesPanel.lead(stale.header, held: false, status: status) == .result("The server did not allow ending this process"))
        #expect(stale.header.note == "Too many processes to list")
    }

    @Test func aHeldOrderSaysSo() {
        let snapshot = listing("c", .live, Scene.rows)
        #expect(
            ProcessesPanel.lead(snapshot.header, held: true, status: PickStatus())
                == .count("Processes 3 \u{00B7} \(L("ui-processes-order-held"))")
        )
        #expect(L("ui-processes-order-held") == "Order held while a row is selected")
        #expect(ProcessesPanel.lead(listing("c", .live, [processRow("a")]).header, held: false, status: PickStatus()) == .count("Processes 1"))
    }

    @Test func theCountFollowsTheLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await Scene.make()
            defer { s.close() }
            let settings = s.fixture.model.settings
            let english = ProcessesPanel.lead(s.store.snapshot, held: false, status: PickStatus())
            try await settings.setLanguage(.tag(tag: "zh-Hans"))
            try await s.until { Labels.shared.language == "zh-Hans" }
            let chinese = ProcessesPanel.lead(s.store.snapshot, held: false, status: PickStatus())
            try await settings.setLanguage(.tag(tag: "en"))
            try await s.until { Labels.shared.language == "en" }
            #expect(english == .count("Processes 3"))
            #expect(chinese == .count("进程 3"))
        }
    }

    @Test func theFilterFieldSetsTheFilter() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.field != nil }
        let field = try #require(s.field)
        field.stringValue = "ng"
        field.delegate?.controlTextDidChange?(Notification(name: NSControl.textDidChangeNotification, object: field))
        #expect(s.rig.stub.calls.contains("setFilter ng"))
    }

    @Test func aNewWatchClearsTheFilterField() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.rig.show(listing(Scene.a, .live, Scene.rows, revision: 2, filter: "ng"))
        try await s.until { s.field?.stringValue == "ng" }
        s.rig.show(listing(Scene.a, .live, Scene.rows, revision: 3))
        try await s.until { s.field?.stringValue == "" }
    }

    @Test func aFilterWithoutMatchesShowsEmpty() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.table != nil }
        var none = listing(Scene.a, .live, [], revision: 2, filter: "zz")
        none.header.total = 3
        s.rig.show(none)
        #expect(s.content == .table)
        try await s.until { s.table == nil && s.field?.stringValue == "zz" }
    }

    @Test func aShownResultDoesNotFollowToAnotherConnection() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.watches == ["watch \(Scene.a)"] }
        s.window.processesStatus.fail("The server did not allow ending this process")
        #expect(ProcessesPanel.lead(s.store.snapshot, held: false, status: s.window.processesStatus) == .result(
            "The server did not allow ending this process"
        ))
        let b = Fixture.Showcase.hosts[1]
        _ = s.sessions.connect(connection: b)
        try await s.until { s.watches.last == "watch \(b)" }
        #expect(s.window.processesStatus.error == nil)
        #expect(ProcessesPanel.lead(s.store.snapshot, held: false, status: s.window.processesStatus) == .count("Processes 3"))
    }

    @Test func showingAgainWatchesAfresh() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.window.visible = false
        try await s.until { s.watches.last == "unwatch" }
        s.window.visible = true
        try await s.until { s.watches == ["watch \(Scene.a)", "unwatch", "watch \(Scene.a)"] }
    }

    @Test func movingToAnotherDockKeepsTheWatch() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        try await s.until { s.watches == ["watch \(Scene.a)"] }
        s.window.processesStatus.fail("Previous panel result")
        s.mounts.panels = [0, 1]
        try await s.until { s.mounts.appeared == 2 }
        #expect(s.window.processesStatus.error == nil)
        s.mounts.panels = [1]
        try await s.until { s.mounts.disappeared == 1 }
        #expect(s.watches == ["watch \(Scene.a)"])
        s.mounts.panels = []
        try await s.until { s.watches == ["watch \(Scene.a)", "unwatch"] }
    }

    @Test func theHeaderFitsTheNarrowestDock() async throws {
        let s = try await Scene.make(width: 160)
        defer { s.close() }
        try await s.until { s.field != nil }
        let field = try #require(s.field)
        let theme = s.fixture.model.settings.theme
        let frame = field.convert(field.bounds, to: s.hosting)
        #expect(frame.minX >= 0)
        #expect(frame.width >= CGFloat(theme.metrics.h28))
        #expect(frame.maxX <= s.hosting.bounds.maxX)
    }

    @Test func bodyReadsNoColumnsFromRust() async throws {
        let s = try await Scene.make(width: 1200)
        defer { s.close() }
        let settings = s.fixture.model.settings
        try await s.until { s.table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("command"))?.isHidden == false }
        #expect(settings.tables["processes"] == nil)
        let hidden = [ColumnState(id: "command", visible: false, userSet: true, width: nil)]
        try await s.fixture.app.settings().setColumns(table: "processes", columns: hidden).wait()
        s.rig.show(listing(Scene.a, .live, Scene.rows + [processRow("a4")], revision: 2))
        try await s.until { s.table?.numberOfRows == 4 }
        #expect(settings.tables["processes"] == nil)
        #expect(s.table?.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("command"))?.isHidden == false)
    }
}
