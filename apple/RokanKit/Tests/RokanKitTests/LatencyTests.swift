// Tests what the sections, dialogs and the matrix of the latency monitor do with the core. Texts, limits and states of the
// core have their tests there. The mock answers the first request of a host at once.
import AppKit
import Carbon.HIToolbox
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private final class RecordingLatency: Latency, @unchecked Sendable {
    let log = OSAllocatedUnfairLock<[String]>(initialState: [])

    private func note(_ call: String) { log.withLock { $0.append(call) } }

    override func claim(connection: String) {
        note("claim \(connection)")
        super.claim(connection: connection)
    }

    override func release(connection: String) {
        note("release \(connection)")
        super.release(connection: connection)
    }

    override func claimMatrix(on: Bool) {
        note("matrix \(on)")
        super.claimMatrix(on: on)
    }

    override func closeCell() {
        note("close")
        super.closeCell()
    }
}

private final class RecordingApp: RokanCore.App, @unchecked Sendable {
    let recording = OSAllocatedUnfairLock<RecordingLatency?>(initialState: nil)

    override func latency() -> Latency {
        recording.withLock {
            let latency = $0 ?? RecordingLatency(unsafeFromHandle: super.latency().uniffiCloneHandle())
            $0 = latency
            return latency
        }
    }
}

private enum CellEnd: CaseIterable {
    case escape, edit, route, filter, scroll, delete, hidden, gone
}

private extension StoreScene {
    static let a = Fixture.Showcase.hosts[0]
    static let api = Fixture.Showcase.hosts[10]
    static let other = Fixture.Showcase.hosts[8]
    static let bare = Fixture.Showcase.hosts[7]
    static let away = Fixture.Showcase.hosts[4]

    static func latency(
        _ scene: MockLatencyScene = .boards, connected: [String] = [a], kind: RokanCore.App.Type = RokanCore.App.self
    ) async throws -> StoreScene {
        let s = try await make(kind: kind)
        #expect(await s.fixture.app.mockLatency(scene: scene))
        for id in connected { s.stores.sessions.connect(connection: id) }
        try await s.fixture.waitUntil(seconds: 8) {
            let online = Set(s.stores.hosts.commandTargets().filter(\.connected).map(\.id))
            return connected.allSatisfy { online.contains($0) && !s.store.panel($0).loading }
        }
        return s
    }

    var store: LatencyStore { fixture.model.latency }

    var calls: [String] { (fixture.app as? RecordingApp)?.recording.withLock(\.self)?.log.withLock(\.self) ?? [] }

    func section(_ connection: String = a, expanded: Bool = true) {
        show(LatencySection(connection: connection, expanded: .constant(expanded)).frame(width: 288))
    }

    func matrix(width: CGFloat = 900, height: CGFloat = 500) async throws {
        show(LatencyMatrixView(actions: actions).frame(width: width, height: height))
        try await until { cells.count > 1 }
    }

    var cells: [String] {
        AX.all(in: frame).compactMap(AX.identifier).filter { $0.hasPrefix("latency-cell-") }
    }

    func cell(_ from: String, _ to: String) -> NSObject? { element("latency-cell-\(from)-\(to)") }

    func scroll(to y: CGFloat) throws {
        let scroll = try #require(hosting.testDescendants.lazy.compactMap { $0 as? NSScrollView }.first { $0.hasVerticalScroller && $0.contentSize.width == 900 })
        scroll.contentView.scroll(to: NSPoint(x: 0, y: min(y, try #require(scroll.documentView).frame.height - scroll.contentSize.height)))
        scroll.reflectScrolledClipView(scroll.contentView)
    }

    func adjust(_ id: String, up: Bool) throws {
        let name = up ? "accessibilityPerformIncrement" : "accessibilityPerformDecrement"
        _ = try #require(element(id)).perform(NSSelectorFromString(name))
    }
}

@MainActor @Suite(.serialized) struct LatencyTests {
    @Test func aHostIsClaimedOnlyWhileItsTargetsAreOnScreen() async throws {
        let s = try await StoreScene.latency(kind: RecordingApp.self)
        defer { s.close() }
        let (claim, release) = ("claim \(StoreScene.a)", "release \(StoreScene.a)")
        var expected: [String] = []
        let then = { (calls: [String]) async throws in
            expected += calls
            try await s.until { s.calls == expected }
        }
        s.section(expanded: false)
        try await then([])
        s.section()
        try await then([claim])
        s.window.visible = false
        try await then([release])
        s.window.visible = true
        try await then([claim])
        s.section(expanded: false)
        try await then([release])
        s.section()
        try await then([claim])
        s.section(StoreScene.api)
        try await then([release, "claim \(StoreScene.api)"])
        s.show(EmptyView())
        try await then(["release \(StoreScene.api)"])
        s.show(LatencyMatrixView(actions: s.actions))
        try await then(["matrix true"])
        s.window.visible = false
        try await then(["matrix false"])
    }

    @Test func theWidgetOfATargetClaimsNoHost() async throws {
        let s = try await StoreScene.latency(kind: RecordingApp.self)
        defer { s.close() }
        let widgets = [MonitorWidget(id: "latency", style: .line)]
        let settings = s.fixture.model.settings
        try await settings.setMonitorWidgets(widgets)
        let fold = { (on: Bool) async throws in
            let edit = LayoutEdit.collapseDetail(defaults: monitorSections(items: widgets), id: "targets", on: on)
            try await settings.editLayout(page: "terminal", panels: [], edit: edit).get()
        }
        try await fold(true)
        let id = try #require(s.store.panel(StoreScene.a).rows.first).id
        s.store.update { $0.setSource(connection: StoreScene.a, id: id) }
        s.stores.sessions.focus(session: try #require(s.stores.sessions.snapshot.sessions.first).id)
        s.show(MonitorPanel().frame(width: 288, height: 800))
        try await s.until { s.element("widget-chart-latency") != nil }
        #expect(s.calls == [])
        let (claim, release) = ("claim \(StoreScene.a)", "release \(StoreScene.a)")
        try await fold(false)
        try await s.until { s.calls == [claim] }
        try await fold(true)
        try await s.until { s.calls == [claim, release] }
        try await fold(false)
        try await s.until { s.calls == [claim, release, claim] }
        s.window.editingWidgets = true
        try await s.until { s.element("widgets-done") != nil && s.element("widget-chart-latency") != nil }
        #expect(s.calls == [claim, release, claim, release])
        s.window.editingWidgets = false
        try await s.until { s.calls == [claim, release, claim, release, claim] }
        s.window.visible = false
        try await s.until { s.calls == [claim, release, claim, release, claim, release] }
    }

    @Test func aTargetUnfoldsAndItsButtonsReachTheCore() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        s.section()
        let rows = s.store.panel(StoreScene.a).rows
        let line = try #require(rows.first { $0.name == "test-api-01" })
        try await s.press("latency-target-\(line.id)")
        try await s.until { s.element("latency-chart") != nil }
        let detail = { s.store.panel(StoreScene.a).expanded }
        #expect(detail()?.id == line.id)

        let summary = AX.value(try #require(s.element("latency-chart")))
        try s.adjust("latency-chart", up: false)
        let points = try #require(detail()).chart.points
        let last = try #require(s.store.hover(StoreScene.a, UInt32(points.count - 1)))
        try await s.until { s.element("latency-chart").map(AX.value) == "\(last.time), \(last.facts.spoken)" }
        #expect(summary != last.facts.spoken)

        try await s.press("latency-range-week")
        try await s.until { detail()?.range == .week }

        try await s.press("latency-route")
        #expect(s.window.route == detail()?.route)

        try await s.press("latency-edit")
        #expect(s.store.form?.chosen == StoreScene.api)
        s.store.update { $0.closeForm() }

        try await s.press("latency-delete")
        try await s.until { !s.store.panel(StoreScene.a).rows.contains { $0.id == line.id } }
        #expect(s.confirmer.asked.count == 1 && s.confirmer.asked[0].title.contains(line.name))

        try await s.press("latency-add")
        #expect(s.store.form?.chosen == nil && s.store.form != nil)
    }

    @Test func aHostWithoutAnAgentOffersIt() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.bare])
        defer { s.close() }
        s.section(StoreScene.bare)
        try await s.press("latency-install")
        try await s.until { s.element("latency-install") == nil && s.element("latency-installing") == nil }
        #expect(s.store.panel(StoreScene.bare).missing == nil)
    }

    @Test(arguments: [
        ([], []), ([nil, nil], []), ([1, 2, 3], [0..<3]), ([nil, 1, nil, 2, 3], [1..<2, 3..<5]), ([1, nil], [0..<1]),
    ] as [([Float?], [Range<Int>])]) func aCurveIsInterruptedWhereNothingAnswered(values: [Float?], runs: [Range<Int>]) {
        #expect(LatencyPlot.runs(values) == runs)
    }

    @Test(arguments: [(-5, 0), (0, 0), (14, 0), (16, 1), (299, 10), (400, 10)] as [(CGFloat, Int)])
    func thePointerNamesTheNearestPart(x: CGFloat, index: Int) {
        #expect(LatencyPlot.index(at: x, of: 11, width: 300) == index)
    }

    @Test func aBarIsAsHighAsItsLossAndAlwaysVisible() {
        let points = [0, 0.01, 0.5, 1].map { LatencyDot(at: 0, gap: false, min: 1, average: 1, max: 1, loss: $0) }
        let bars = LatencyPlot.bars(points, in: CGSize(width: 300, height: 96), scale: 2)
        #expect(bars.map(\.height) == [4, 28, 56] && bars.map(\.maxY) == [96, 96, 96] && bars.map(\.midX) == [100, 200, 300])
    }

    @Test func theFormHandsOverWhatIsTypedAndClosesWhenItIsSaved() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        s.show(Color.clear.frame(width: 900, height: 800))
        s.store.update { $0.openForm(connection: StoreScene.a, target: .new) }
        s.show(LatencyFormSheet())
        try await s.until { s.element("latency-form-save").map(AX.enabled) == false }
        try await s.press("latency-target")
        try await s.press("latency-host-address")
        try await s.type("not an address", into: "latency-address")
        #expect(s.store.form?.address == "not an address" && s.store.form?.problems.isEmpty == true)
        try s.enter("latency-address")
        try await s.until { s.store.form?.problems.map(\.field) == [.address] }
        #expect(s.element("latency-form-save").map(AX.enabled) == false)
        try await s.type("192.0.2.77", into: "latency-address")
        s.store.update { $0.editForm(change: .tcp(on: true)) }
        try await s.type("8443", into: "latency-port")
        try await s.type("Gate", into: "latency-name")
        try await s.press("latency-form-save")
        try await s.until { s.store.form == nil }
        try await s.until { s.store.panel(StoreScene.a).rows.contains { $0.name == "Gate" } }
    }

    @Test func nothingChangesAFormThatIsBeingSaved() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        s.show(Color.clear.modifier(LatencyPresentation()))
        s.store.update {
            $0.openForm(connection: StoreScene.a, target: .new)
            $0.editForm(change: .type)
            $0.editForm(change: .address(text: "192.0.2.77"))
        }
        let shown = { (id: String) in AX.find(id, in: s.frame.attachedSheet) }
        try await s.until { shown("latency-form-save").map(AX.enabled) == true }
        let sheet = try #require(s.frame.attachedSheet)
        #expect(s.fixture.app.mockHold(call: MockCall.latency))
        try s.key(NSCarriageReturnCharacter, kVK_Return, in: sheet)
        try await s.until { s.store.form?.saving == true && shown("latency-name").map(AX.enabled) == false }
        let form = s.store.form
        #expect(["latency-form-cancel", "latency-form-save", "latency-address"].allSatisfy { shown($0).map(AX.enabled) == false })
        AX.press(try #require(shown("latency-form-cancel")))
        try s.key(NSCarriageReturnCharacter, kVK_Return, in: sheet)
        try s.key(0x1b, kVK_Escape, in: sheet)
        try s.key(Int(UnicodeScalar("7").value), kVK_ANSI_7, in: sheet)
        #expect(s.store.form == form && s.frame.attachedSheet === sheet)
        #expect(s.fixture.app.mockRelease(call: MockCall.latency))
        try await s.until { s.store.form == nil && s.store.panel(StoreScene.a).rows.count { $0.name == "192.0.2.77" } == 1 }
    }

    @Test func aTargetChangedElsewhereIsLoadedAgain() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        let id = try #require(s.store.panel(StoreScene.a).rows.first).id
        s.store.update { $0.openForm(connection: StoreScene.a, target: .edit(id: id)) }
        #expect(s.fixture.app.mockLatencyEdit(connection: StoreScene.a, id: id))
        s.show(LatencyFormSheet())
        try await s.type("33", into: "latency-alert-loss-limit")
        try await s.press("latency-form-save")
        try await s.press("latency-form-reload")
        try await s.until { s.element("latency-form-reload") == nil }
        #expect(s.store.form?.loss == "33")
        try await s.press("latency-form-save")
        try await s.until { s.store.form == nil }
    }

    @Test func mutualMonitoringEndsWithAToast() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.other, StoreScene.api])
        defer { s.close() }
        s.window.toasts.attach(to: s.frame, settings: s.fixture.model.settings)
        s.show(Color.clear.modifier(LatencyPresentation()))
        let rows = [StoreScene.a, StoreScene.other, StoreScene.api].compactMap { s.stores.hosts.hosts.row(id: $0) }
        await s.actions.perform(.monitorLatency, rows: rows)
        try await s.until { s.store.mutual?.canStart == true }
        #expect(s.store.mutual?.rows.count == 6)
        let sheet = { s.frame.attachedSheet }
        try await s.until { AX.find("latency-directions", in: sheet()) != nil }
        s.store.update { $0.startMutual() }
        try await s.until { s.store.mutual == nil && s.window.toasts.text != nil }
    }

    @Test func theMatrixIsReadAndDrivenWithTheKeyboard() async throws {
        let hosts = [StoreScene.a, StoreScene.other, StoreScene.api]
        let s = try await StoreScene.latency(connected: hosts)
        defer { s.close() }
        try await s.matrix()
        let matrix = s.store.matrix(s.stores.hosts.shown())
        let row = try #require(matrix.rows.first { $0.connection == StoreScene.a })
        let column = try #require(matrix.columns.firstIndex { $0.connection == StoreScene.api })
        let cell = try #require(s.cell(StoreScene.a, StoreScene.api))
        #expect(AX.name(cell) == "prod-web-01, test-api-01")
        let loss = try #require(row.cells[column].loss)
        #expect(AX.value(cell) == "\(row.cells[column].delay.text), \(loss.text)")
        #expect(s.cell(StoreScene.a, StoreScene.a) == nil)

        try s.click("latency-start-\(StoreScene.a)")
        try await s.until { s.stores.hosts.selected?.id == StoreScene.a }
        for end in matrix.columns[...column] where end.connection != StoreScene.a { try s.key(NSRightArrowFunctionKey, kVK_RightArrow) }
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.store.cell?.ways.first(where: \.chosen)?.to == StoreScene.api && s.element("latency-cell-chart") != nil }
        try s.adjust("latency-cell-chart", up: false)
        try await s.press("latency-way-\(StoreScene.api)")
        s.store.update { _ in }
        #expect(s.store.cell?.ways.first(where: \.chosen)?.from == StoreScene.api)
        try await s.until { s.store.cell?.detail.map(\.summary.spoken) == s.element("latency-cell-chart").map(AX.value) }
        try await s.press("latency-cell-edit")
        #expect(s.store.cell == nil && s.store.form?.chosen == StoreScene.a)
        s.store.update { $0.closeForm() }

        let empty = try #require(row.cells.firstIndex { $0.state == .empty })
        AX.press(try #require(s.cell(StoreScene.a, matrix.columns[empty].connection)))
        #expect(s.store.form?.chosen == matrix.columns[empty].connection)
    }

    @Test func theKeyboardPlaceStaysWithItsHosts() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.api])
        defer { s.close() }
        try await s.matrix()
        let columns = { s.store.matrix(s.stores.hosts.shown()).columns.map(\.connection) }
        let first = columns()[0]
        #expect(columns()[1] == StoreScene.a)
        try s.click("latency-start-\(StoreScene.api)")
        try await s.until { s.stores.hosts.selected?.id == StoreScene.api }
        for _ in 0..<2 { try s.key(NSRightArrowFunctionKey, kVK_RightArrow) }
        for _ in 0..<2 { try s.key(NSUpArrowFunctionKey, kVK_UpArrow) }
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[5])
        try await s.until { columns()[1] == Fixture.Showcase.hosts[5] && s.element("latency-start-\(columns()[1])") != nil }
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        #expect(s.store.form?.chosen == first)
    }

    @Test func theMatrixBuildsOnlyWhatIsInView() async throws {
        let hosts = Array(Fixture.Showcase.hosts.prefix(12))
        let s = try await StoreScene.latency(.many, connected: hosts)
        defer { s.close() }
        try await s.matrix(width: 176 + 3 * 120, height: 32 + 28 + 4 * 44)
        try await s.until { s.cells.count <= 16 && s.cells.count >= 9 }
        let columns = s.store.matrix(s.stores.hosts.shown()).columns.map(\.connection)
        try s.click("latency-start-\(columns[0])")
        try await s.until { s.stores.hosts.selected?.id == columns[0] }
        for _ in columns { try s.key(NSRightArrowFunctionKey, kVK_RightArrow) }
        for _ in columns { try s.key(NSDownArrowFunctionKey, kVK_DownArrow) }
        try await s.until { s.cell(columns[10], columns[11]) != nil && s.cell(columns[0], columns[1]) == nil }
        #expect(s.cells.count <= 20)
        #expect(s.element("latency-start-\(columns[11])").map(AX.frame)?.minX == s.element("latency-matrix").map(AX.frame)?.minX)
    }

    @Test func aPlacePartlyOutOfViewIsOnlyBroughtBack() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.api])
        defer { s.close() }
        try await s.matrix(height: 130)
        let start = try #require(s.store.matrix(s.stores.hosts.shown()).rows.first).connection
        try s.click("latency-start-\(start)")
        try await s.until { s.stores.hosts.selected?.id == start }
        s.stores.hosts.selected = nil
        let top = { s.element("latency-start-\(start)").map(AX.frame)?.maxY }
        let place = try #require(top())
        try s.scroll(to: 20)
        try await s.until { top() == place + 20 }
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { top() == place }
        #expect(s.stores.hosts.selected == nil)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.stores.hosts.selected?.id == start }
    }

    @Test func aRowThatCannotBeReadSaysWhy() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.api, StoreScene.bare])
        defer { s.close() }
        try await s.matrix()
        #expect(s.element("latency-connect-\(StoreScene.away)") != nil && s.element("latency-install") != nil)
        #expect(s.cells.allSatisfy { !$0.hasPrefix("latency-cell-\(StoreScene.away)") })
        try s.click("latency-start-\(StoreScene.away)")
        try await s.until { s.stores.hosts.selected?.id == StoreScene.away }
        try s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        try await s.until { s.cells.contains { $0.hasPrefix("latency-cell-\(StoreScene.away)") } }
    }

    @Test(arguments: CellEnd.allCases) fileprivate func anOpenCellIsClosedOnce(end: CellEnd) async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.api], kind: RecordingApp.self)
        defer { s.close() }
        s.show(LatencyMatrixView(actions: s.actions).frame(width: 900, height: 130).modifier(LatencyPresentation()))
        try await s.until { s.cell(StoreScene.a, StoreScene.api) != nil }
        AX.press(try #require(s.cell(StoreScene.a, StoreScene.api)))
        try await s.until { s.element("latency-cell-chart") != nil }
        #expect(s.cell(StoreScene.a, StoreScene.api).map(AX.selected) == true)
        let route = try #require(s.store.cell?.detail).route
        switch end {
        case .escape: try s.key(0x1b, kVK_Escape)
        case .edit: try await s.press("latency-cell-edit")
        case .route: try await s.press("latency-cell-route")
        case .filter: s.stores.hosts.setQuery("zzz")
        case .scroll: try s.scroll(to: .infinity)
        case .delete:
            let id = try #require(s.store.cell?.detail).id
            #expect(s.store.deletion(StoreScene.a, id) != nil)
            s.store.update { $0.confirmDelete(connection: StoreScene.a, id: id) }
        case .hidden: s.window.visible = false
        case .gone: s.show(EmptyView())
        }
        try await s.until { s.store.opened == nil && s.store.cell == nil && s.element("latency-cell-chart") == nil }
        if end == .edit {
            try await s.until { s.frame.attachedSheet != nil }
            s.store.update { $0.closeForm() }
            try await s.until { s.frame.attachedSheet == nil }
        }
        #expect(s.window.route == (end == .route ? route : nil))
        if [.escape, .edit, .route].contains(end) {
            #expect(s.calls.count { $0 == "close" } == 1)
            try s.key(NSCarriageReturnCharacter, kVK_Return)
            try await s.until { s.store.opened == LatencyPair(from: StoreScene.a, to: StoreScene.api) }
            s.store.closeCell()
        }
        s.show(EmptyView())
        try await s.until { s.calls.contains("matrix false") }
        #expect(s.calls.count { $0 == "close" } == ([.escape, .edit, .route].contains(end) ? 2 : 1))
    }

    @Test func theDialogsKeepTheirButtonsInALowWindow() async throws {
        let s = try await StoreScene.latency(connected: [StoreScene.a, StoreScene.other, StoreScene.api])
        defer { s.close() }
        s.window.size.height = 340
        let fits = { (button: String) in
            s.element(button).map(AX.frame).map { $0.height > 0 && $0.minY > s.frame.frame.midY - 170 } == true
        }
        s.store.update { $0.openForm(connection: StoreScene.a, target: .new) }
        s.store.update { $0.editForm(change: .type) }
        s.show(LatencyFormSheet())
        try await s.until { fits("latency-form-save") }
        s.store.update { $0.closeForm() }
        s.store.update { $0.openMutual(hosts: [StoreScene.a, StoreScene.other, StoreScene.api]) }
        try await s.until { s.store.mutual?.canStart == true }
        s.show(LatencyMutualSheet())
        try await s.until { fits("latency-mutual-confirm") }
    }

    @Test func theWidgetShowsTheTargetChosenInItsHeading() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        try await s.fixture.model.settings.setMonitorWidgets([MonitorWidget(id: "latency", style: .value)])
        s.stores.sessions.focus(session: try #require(s.stores.sessions.snapshot.sessions.first).id)
        s.show(MonitorPanel().frame(width: 288, height: 800))
        try await s.press("latency-source")
        let source = { s.store.source(StoreScene.a) }
        let target = try #require(source().targets.first { $0.name == "test-api-01" })
        try await s.press("latency-source-\(target.id)")
        try await s.until { source().id == target.id && s.element("widget-chart-latency").map(AX.name) == target.name }
        #expect(s.element("latency-source-loss") != nil)
        s.window.editingWidgets = true
        try await s.until { s.element("widgets-done") != nil && s.element("widget-chart-latency").map(AX.name) == target.name }
        #expect(s.element("widgets-latency-ui-widgets-line").map(AX.enabled) == false)
        s.window.editingWidgets = false
        try await s.press("latency-source")
        try await s.press("latency-source-local")
        try await s.until { source().id == nil && s.element("latency-source-loss") == nil && s.element("widget-chart-latency") == nil }
        #expect(s.fixture.model.settings.monitorWidgets == [MonitorWidget(id: "latency", style: .value)])
    }

    @Test func aWidgetIsMovedPastTheSectionOfTheTargets() async throws {
        let s = try await StoreScene.latency()
        defer { s.close() }
        let settings = s.fixture.model.settings
        try await settings.setMonitorWidgets(["cpu", "network", "disk"].map { MonitorWidget(id: $0, style: .line) })
        s.stores.sessions.focus(session: try #require(s.stores.sessions.snapshot.sessions.first).id)
        s.show(MonitorPanel().frame(width: 288, height: 800))
        let move = { (id: String, name: String) in
            AX.all(in: s.frame).contains { AX.name($0).hasPrefix(widgetTitle(id: id)) && AX.perform(L(name), on: $0) }
        }
        try await s.until { move("disk", "ui-move-up") }
        try await s.until { settings.monitorWidgets.map(\.id) == ["cpu", "disk", "network"] }
        #expect(!move("targets", "ui-move-up"))
    }
}
