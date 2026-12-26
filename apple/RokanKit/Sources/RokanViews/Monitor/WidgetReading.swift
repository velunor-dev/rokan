// Disk, latency, process and forwarding counts have no stored series. Collect real samples while visible.
// A relative bar or ring for an unbounded quantity uses the observed peak, never a guessed capacity.
// The latency widget shows the delay from this computer or that from the host to one of its targets. Its heading has the
// value and the choice between them, so its curve needs no caption.
import RokanCore
import RokanKit
import SwiftUI

struct WidgetReading: View {
    let widget: MonitorWidget
    let live: MonitorDisplay.Live
    var compact = false
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var store
    @Environment(ProcessesStore.self) private var processes
    @Environment(ForwardsStore.self) private var forwards
    @Environment(AppModel.self) private var app
    private var theme: Theme { settings.theme }
    private var latencyHeight: CGFloat { compact ? 56 : 96 }

    @ViewBuilder var body: some View {
        let id = widget.id
        let title = widgetTitle(id: id)
        switch id {
        case "cpu":
            figure(title, live.cpu, chart: live.cpuChart)
        case "memory", "swap":
            let memory = id == "memory"
            let value = memory ? live.memory : live.swap
            let chart = history(top: 100) { point in (memory ? point.memory : point.swap).map { Double($0) / 10 } }
            if let value {
                if memory, widget.style == .ring, let swap = live.swap, !settings.monitorWidgets.contains(where: { $0.id == "swap" }) {
                    HStack {
                        figure(title, value, chart: chart)
                        ring(L("ui-monitor-swap"), swap).rokanTooltip(L("ui-tip-swap"))
                    }
                } else {
                    figure(title, value, chart: chart)
                }
            } else { ListRow(text: MonitorDisplay.dash) }
        case "network", "io":
            let net = id == "network"
            let chart = net ? live.networkChart : live.ioChart
            if widget.style == .line {
                plot(title, chart: chart, value: net ? "\(live.rx) / \(live.tx)" : "\(live.read) / \(live.written)", axis: net ? live.networkAxis : live.ioAxis)
            } else {
                let values = net ? [(L("ui-monitor-down"), live.rx), (L("ui-monitor-up"), live.tx)] :
                    [(L("ui-monitor-read"), live.read), (L("ui-monitor-write"), live.written)]
                let series = chart.above.filter { !$0.dashed }
                let peak = series.flatMap(\.values).compactMap(\.self).max() ?? 0
                let layout = widget.style == .ring ? AnyLayout(HStackLayout()) : AnyLayout(VStackLayout(spacing: 0))
                layout {
                    ForEach(series.indices, id: \.self) { index in
                        let fraction = (series[index].values.last ?? nil).map { peak > 0 ? $0 / peak : 0 }
                        figure(values[index].0, .init(text: values[index].1, level: .normal, fraction: fraction), chart: chart, percent: false)
                    }
                }
                .rokanTooltip(L("ui-widgets-rate"))
            }
        case "disk":
            if live.filesystems.isEmpty { ListRow(text: MonitorDisplay.dash) }
            let columns = widget.style == .ring ? 2 : 1
            LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: columns), spacing: 0) {
                ForEach(live.filesystems, id: \.path) { disk in
                    sampled(name: disk.path, text: disk.share, number: disk.fraction, level: disk.level, percent: true)
                }
            }
        case "latency" where app.latency.source(live.connection).id != nil:
            target(app.latency.source(live.connection))
        case "load" where live.minuteLoad == nil || live.load == MonitorDisplay.dash, "latency" where store.host?.usage.latency == nil:
            Text(missingWidget(id: id)).foregroundStyle(theme.color(.textSecondary))
        case "load":
            let chart = history { $0.load.map { Double($0) / 100 } }
            let fraction = (chart.above.first?.values.last ?? nil).map { chart.top > 0 ? $0 / chart.top : 0 }
            figure(title, .init(text: widget.style == .ring ? live.minuteLoad ?? live.load : live.load, level: .normal, fraction: fraction), chart: chart, percent: false)
        case "latency":
            let usage = store.host?.usage
            SampledWidget(text: usage?.latencyText ?? "", number: usage?.latency.map { Double($0) }) { value, chart in
                if widget.style == .line {
                    let axis = latencyAxis(peak: UInt32(chart.top))
                    AreaChart(chart: chart.scaled(to: Double(axis.top)), height: latencyHeight * CGFloat(theme.metrics.scale), label: title,
                              value: value.text, identifier: "widget-chart-latency", axis: axis.ticks)
                } else {
                    figure(title, value, chart: chart, percent: false)
                }
            }
        case "processes":
            let snapshot = processes.snapshot
            let count = snapshot.connection == live.connection ? snapshot.total : nil
            sampled(name: title, text: count.map(String.init) ?? "", number: count.map { Double($0) })
        case "forwards":
            let count = forwards.snapshot.runningRows.filter { $0.connection == live.connection }.count
            sampled(name: title, text: String(count), number: Double(count))
        default: EmptyView()
        }
    }

    @ViewBuilder private func target(_ source: LatencySource) -> some View {
        if let chart = source.chart, let delay = source.delay {
            let spoken = [delay.text, source.loss?.text].compactMap(\.self).joined(separator: ", ")
            LatencyChartView(chart: chart, label: source.name, value: spoken, identifier: "widget-chart-latency", height: latencyHeight) { index in
                app.latency.hoverSource(live.connection, index)
            }
            .id(source.id)
        }
    }

    private func sampled(name: String, text: String, number: Double?, level: MonitorLevel = .normal, percent: Bool = false) -> some View {
        SampledWidget(text: text, number: number, level: level, percent: percent) { value, chart in
            figure(name, value, chart: chart, percent: percent)
        }
    }

    private func history(top: Double? = nil, _ value: (MonitorPoint) -> Double?) -> Chart {
        let values = store.points.map(value)
        let base = live.cpuChart
        return Chart(times: base.times, gaps: base.gaps, end: base.end, window: base.window,
                     top: top ?? values.compactMap(\.self).max() ?? 0,
                     above: [.init(values: values, color: .chartBlue, dashed: false)], below: [], bucketWidth: base.bucketWidth)
    }

    @ViewBuilder private func figure(_ name: String, _ value: MonitorDisplay.Value, chart: Chart, percent: Bool = true) -> some View {
        let identifier = "widget-\(widget.id)-\(name)"
        switch widget.style {
        case .bar:
            LiveMonitor.usage(theme, name, value, identifier: identifier)
        case .value:
            LiveMonitor.usage(theme, name, .init(text: value.text, level: value.level, fraction: nil, alarm: value.alarm), identifier: identifier)
        case .ring:
            ring(name, value, percent: percent)
        case .line:
            let axis = percent ? MonitorGrid.percent : axisTicks(top: chart.top)
            plot(name, chart: chart, value: value.text, axis: axis, level: value.level)
        }
    }

    @ViewBuilder private func plot(_ name: String, chart: Chart, value: String, axis: [String], level: MonitorLevel = .normal) -> some View {
        AreaChart(chart: chart, height: 56 * CGFloat(theme.metrics.scale), label: name, value: value,
                  identifier: "widget-chart-\(widget.id)", axis: axis)
        if !compact {
            Text(verbatim: "\(name) · \(value)")
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(level == .normal ? .textTertiary : MonitorDisplay.color(level)))
                .padding(.horizontal, theme.spacing(3))
        }
    }

    static func ringText(_ fraction: Double) -> String {
        RokanCore.percent(permille: UInt16(clamping: Int((fraction * 1000).rounded())))
    }

    private func ring(_ name: String, _ value: MonitorDisplay.Value, percent: Bool = true) -> some View {
        let side = CGFloat(theme.metrics.h56)
        let stroke = theme.spacing(1)
        let color: ThemeColorName = value.level == .normal ? .chartBlue : MonitorDisplay.color(value.level)
        let text = percent ? value.fraction.map(Self.ringText) ?? MonitorDisplay.dash : value.text
        return VStack(spacing: theme.spacing(1)) {
            ZStack {
                Circle().stroke(theme.color(.track), lineWidth: stroke)
                Circle().trim(from: 0, to: min(1, value.fraction ?? 0)).stroke(theme.color(color), lineWidth: stroke)
                    .rotationEffect(.degrees(-90))
                Text(text).font(Font(theme.font(.small))).numeric().lineLimit(1).minimumScaleFactor(0.7)
            }
            .frame(width: side, height: side)
            Text(name).font(Font(theme.font(.small))).lineLimit(1).truncationMode(.middle)
        }
        .frame(maxWidth: .infinity).padding(.vertical, theme.spacing(2))
        .accessibilityElement(children: .combine)
        .accessibilityValue(MonitorPanel.spoken(value.text, value.level))
        .rokanTooltip(MonitorPanel.levelHelp(value) ?? "")
    }
}

private struct SampledWidget<Content: View>: View {
    let text: String
    let number: Double?
    var level: MonitorLevel = .normal
    var percent = false
    @ViewBuilder let content: (MonitorDisplay.Value, Chart) -> Content
    @Environment(MonitorStore.self) private var store
    @State private var samples: [(at: UInt64, gap: Bool, value: Double?)] = []

    var body: some View {
        let top = percent ? 1 : samples.compactMap(\.value).max() ?? 0
        let value = MonitorDisplay.Value(text: text.isEmpty ? MonitorDisplay.dash : text, level: level,
                                         fraction: number.map { top > 0 ? min(1, $0 / top) : 0 })
        let chart = Chart(times: samples.map(\.at), gaps: samples.map(\.gap), end: samples.last?.at ?? 0,
                          window: MonitorDisplay.window(.live), top: percent ? 100 : top,
                          above: [.init(values: samples.map { $0.value.map { percent ? $0 * 100 : $0 } }, color: .chartBlue, dashed: false)], below: [])
        content(value, chart)
            .onChange(of: store.host?.at, initial: true) { _, at in
                guard let at else { return }
                samples.removeAll { $0.at >= at || at - $0.at > MonitorDisplay.window(.live) }
                samples.append((at, samples.isEmpty, number))
            }
    }
}
