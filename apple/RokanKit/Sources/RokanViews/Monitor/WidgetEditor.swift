// Order and style are shared across hosts. Collapse state stays with the terminal dock. A target of the latency widget is
// always a curve, so its style waits, unchanged, for the delay from this computer.
import RokanCore
import RokanKit
import SwiftUI

extension WindowState {
    func saveWidgets(_ widgets: [MonitorWidget]?, settings: SettingsStore) {
        guard !widgetStatus.isWriting else { return }
        widgetStatus.run(pending: widgets) { try await settings.setMonitorWidgets(widgets) }
    }

    func moveWidget(_ id: String, to target: String, settings: SettingsStore) {
        var widgets = settings.monitorWidgets
        guard let from = widgets.firstIndex(where: { $0.id == id }),
              let to = widgets.firstIndex(where: { $0.id == target }), from != to else { return }
        let item = widgets.remove(at: from)
        widgets.insert(item, at: to)
        saveWidgets(widgets, settings: settings)
    }
}

struct WidgetEditor: View {
    let live: MonitorDisplay.Live?
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app

    static let available = ["cpu", "memory", "disk", "network", "load", "processes", "io", "latency", "forwards", "swap"]
    static let styles: [(style: WidgetStyle, icon: Icon, label: String)] = [
        (.bar, .chartBar, "ui-widgets-bar"), (.ring, .radioButton, "ui-widgets-ring"),
        (.line, .chartLine, "ui-widgets-line"), (.value, .hash, "ui-widgets-value"),
    ]

    private var theme: Theme { settings.theme }
    private var items: [MonitorWidget] { window.widgetStatus.value(settings.monitorWidgets) }

    var body: some View {
        let ids = items.map(\.id)
        let extra = Self.available.filter { !ids.contains($0) }
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h40)) {
                Text(L("ui-widgets-edit")).font(Font(theme.font(.title)))
                Spacer(minLength: 0)
                Button(L("ui-widgets-reset")) { window.saveWidgets(nil, settings: settings) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                Button(L("ui-done")) { window.editingWidgets = false }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    .accessibilityIdentifier("widgets-done")
            }
            DetailSections(page: "terminal", order: DetailOrder(ids: ids), reorder: {
                window.moveWidget($0, to: $1, settings: settings)
            }, footer: {
                if !extra.isEmpty {
                    PanelShell(title: L("ui-widgets-add"), meta: String(extra.count), embedded: true, trailing: { Spacer() }) {
                        LazyVGrid(columns: [GridItem(.adaptive(minimum: CGFloat(theme.metrics.h44) * 2))], alignment: .leading) {
                            ForEach(extra, id: \.self) { id in
                                Button {
                                    window.saveWidgets(items + [MonitorWidget(id: id, style: .value)], settings: settings)
                                } label: {
                                    Label(widgetTitle(id: id), icon: .plus)
                                }
                                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                                .accessibilityIdentifier("widgets-add-\(id)")
                            }
                        }
                        .padding(theme.spacing(2))
                    }
                }
            }) { id, _ in
                if let widget = items.first(where: { $0.id == id }) {
                    heading(widget)
                    if let live { WidgetReading(widget: widget, live: live, compact: true) }
                }
            }
        }
        .disabled(window.widgetStatus.isWriting)
        .accessibilityElement(children: .contain).accessibilityIdentifier("widget-editor")
    }

    private func heading(_ widget: MonitorWidget) -> some View {
        let id = widget.id
        let name = widgetTitle(id: id)
        let source = id == "latency" ? live.map { app.latency.source($0.connection) } : nil
        return PanelHeader {
            DragGrip()
            Text(name).font(Font(theme.font(.body, weight: .semibold)))
            if let live {
                let summary = switch id {
                case "cpu": live.cpu.text
                case "memory": live.memory.text
                case "disk": String(live.filesystems.count)
                default: source?.name ?? ""
                }
                let level = LiveMonitor.headingLevel(id, widget.style, live)
                Text(summary).lineLimit(1).truncationMode(.middle).font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(level == .normal ? .textSecondary : MonitorDisplay.color(level)))
            }
            Spacer(minLength: 0)
            SegControl(labelID: "ui-pin-style", choices: Self.styles.map {
                Choice(value: $0.style, title: L($0.label), identifier: "widgets-\(id)-\($0.label)", icon: $0.icon)
            }, selected: widget.style, size: .compact) { style in
                let updated = MonitorWidget(id: id, style: style)
                window.saveWidgets(items.map { $0.id == id ? updated : $0 }, settings: settings)
            }
            .disabled(source?.id != nil)
            .opacity(source?.id == nil ? 1 : Double(theme.metrics.disabledOpacity))
            IconButton(symbol: .x, label: L("ui-widgets-remove", ["name": name]), size: .inline, action: {
                window.saveWidgets(items.filter { $0.id != id }, settings: settings)
            }, identifier: "widgets-remove-\(id)")
        }
        .modifier(MovableHeading())
    }
}
