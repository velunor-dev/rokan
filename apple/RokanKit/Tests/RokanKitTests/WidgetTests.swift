import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct WidgetTests {
    @Test func ringTextRoundsLikeThePanel() {
        #expect([145, 345, 995].map { WidgetReading.ringText(Double($0) / 1000) } == ["15%", "35%", "100%"])
    }

    @Test func styleSymbolsExist() {
        #expect(WidgetEditor.styles.map(\.icon) == [.chartBar, .radioButton, .chartLine, .hash])
    }

    @Test func globalOrderStyleAndReset() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let defaults = settings.monitorWidgets
        let window = WindowState()
        let custom = [MonitorWidget(id: "memory", style: .ring), MonitorWidget(id: "load", style: .value)]
        try await settings.setMonitorWidgets(custom)
        window.moveWidget("load", to: "memory", settings: settings)
        try await fixture.waitUntil { !window.widgetStatus.isWriting }
        #expect(settings.monitorWidgets == Array(custom.reversed()))
        #expect(fixture.app.settings().monitorWidgets() == settings.monitorWidgets)
        window.saveWidgets(nil, settings: settings)
        try await fixture.waitUntil { !window.widgetStatus.isWriting }
        #expect(settings.monitorWidgets == defaults)
        #expect(window.widgetStatus.error == nil)
    }

    @Test func everyMetricRendersInEachStyle() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let connection = Fixture.Showcase.hosts[0]
        stores.sessions.connect(connection: connection)
        let monitor = stores.monitor
        let owner = UUID().uuidString
        monitor.claim(owner, connection: connection)
        defer { monitor.release(owner) }
        try await fixture.waitUntil(seconds: 8) { monitor.host != nil && monitor.points.count > 1 }
        monitor.seedChartHistory()
        #expect(monitor.points.count == 180)
        #expect(monitor.points.last?.at == monitor.host?.at)
        #expect(Set(monitor.points.compactMap(\.cpu)).count > 10)
        for rate in [\MonitorPoint.rx, \.tx, \.read, \.written] {
            #expect(Set(monitor.points.compactMap { $0[keyPath: rate] }).count > 10)
        }
        let state = MonitorPanel.display(focused: stores.sessions.focusedSession?.target, store: monitor).state
        guard case .live(let live) = state else { Issue.record("Expected showcase readings"); return }
        let window = WindowState()
        let editor = WidgetEditor(live: live)
            .environment(fixture.model).environment(window).environment(fixture.model.settings).environment(monitor)
            .environment(stores.processes).environment(stores.forwards)
            .frame(width: 320, height: 720)
        let mounted = NSHostingController(rootView: editor)
        mounted.view.layoutSubtreeIfNeeded()
        #expect(mounted.view.fittingSize.width == 320)
        for style in WidgetEditor.styles {
            let widgets = WidgetEditor.available.map { MonitorWidget(id: $0, style: style.style) }
            try await fixture.model.settings.setMonitorWidgets(widgets)
            let view = VStack {
                ForEach(widgets, id: \.id) { widget in WidgetReading(widget: widget, live: live) }
            }
            .frame(width: 320)
            .environment(fixture.model).environment(window).environment(fixture.model.settings).environment(monitor)
            .environment(stores.processes).environment(stores.forwards)
            let size = NSHostingController(rootView: view).view.fittingSize
            #expect(size.width == 320 && size.height > 0)
        }
    }
}
