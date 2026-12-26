// The curve of one target with the band between its lowest and highest delays, its gaps and the bars of its loss. The
// panel, the popover of the matrix and the widget show the same view. Parts lie evenly between the two edges, a part
// without a reply interrupts the curve, and one without data leaves everything empty.
//
// The curve is drawn again only when its data, the theme or the size changes: the marker of the pointed part is a layer
// of its own. It lies on the smoothed curve, the reading beside it is the measured value. The band is the area under the highest delays without that under the lowest ones, so both edges keep the
// smoothing of the curve. The bars are one path, or neighbours would darken where they overlap.
//
// A chart without parts, whose history could not be read, has nothing to mark.
//
// The readings float above everything in the window, since a panel clips its content and the chart of a widget is lower
// than they are. dropdownHost() draws them. The arrow keys and the adjustment of the screen reader move the marker too,
// past the parts without data.
// It goes with the focus and the range; whoever shows another target in the same place gives the chart a new identity.
import RokanCore
import RokanKit
import SwiftUI

enum LatencyPlot {
    static func x(_ index: Int, of count: Int, width: CGFloat) -> CGFloat {
        CGFloat(index) * width / CGFloat(count - 1)
    }

    static func index(at x: CGFloat, of count: Int, width: CGFloat) -> Int {
        min(count - 1, max(0, Int((x / width * CGFloat(count - 1)).rounded())))
    }

    static func place(_ index: Int, _ value: Float, in plot: CGRect, of chart: LatencyChart) -> CGPoint {
        CGPoint(x: x(index, of: chart.points.count, width: plot.width), y: plot.maxY - CGFloat(value / chart.top) * plot.height)
    }

    static func marker(_ index: Int, in plot: CGRect, of chart: LatencyChart) -> CGPoint? {
        guard let run = runs(chart.points.map(\.average)).first(where: { $0.contains(index) }) else { return nil }
        let line = run.compactMap { index in chart.points[index].average.map { place(index, $0, in: plot, of: chart) } }
        return CGPoint(x: line[index - run.lowerBound].x, y: ChartSamples.heights(line)[index - run.lowerBound])
    }

    static func runs(_ values: [Float?]) -> [Range<Int>] {
        var runs: [Range<Int>] = []
        for index in values.indices where values[index] != nil {
            if runs.last?.upperBound == index { runs[runs.count - 1] = runs[runs.count - 1].lowerBound..<index + 1 }
            else { runs.append(index..<index + 1) }
        }
        return runs
    }

    static func bars(_ points: [LatencyDot], in size: CGSize, scale: CGFloat) -> [CGRect] {
        let width = min(3 * scale, 2 * x(1, of: points.count, width: size.width))
        return points.indexed.compactMap { index, point in
            guard point.loss > 0 else { return nil }
            let height = max(2 * scale, CGFloat(point.loss) * 28 * scale)
            return CGRect(x: x(index, of: points.count, width: size.width) - width / 2, y: size.height - height, width: width, height: height)
        }
    }

    static func trace(_ values: [Float?], _ point: (Int, Float) -> CGPoint) -> Path {
        var path = Path()
        for run in runs(values) {
            let points = run.compactMap { index in values[index].map { point(index, $0) } }
            path.addPath(ChartSamples.curve(points))
            if points.count == 1 { path.addLine(to: points[0]) }
        }
        return path
    }
}

extension LatencyTone {
    var color: ThemeColorName {
        switch self {
        case .plain: .text
        case .muted: .textTertiary
        case .warning: .statusWarn
        case .alert: .textAlert
        }
    }
}

extension [LatencyFact] {
    var spoken: String { map { "\($0.label) \($0.value.text)" }.joined(separator: ", ") }
}

private struct LatencyCurve: View, Equatable {
    let chart: LatencyChart
    let theme: Theme

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { lhs.chart == rhs.chart && lhs.theme == rhs.theme }

    var body: some View {
        Canvas { context, size in
            let scale = CGFloat(theme.metrics.scale)
            let plot = MonitorGrid.plot(size: size, scale: scale)
            let points = chart.points
            let blue = theme.color(.chartBlue)
            func place(_ index: Int, _ value: Float) -> CGPoint { LatencyPlot.place(index, value, in: plot, of: chart) }
            var band = Path()
            for run in LatencyPlot.runs(points.map(\.average)) {
                let edge = [CGPoint(x: place(run.upperBound - 1, 0).x, y: plot.maxY), CGPoint(x: place(run.lowerBound, 0).x, y: plot.maxY)]
                for value in [\LatencyDot.max, \.min] {
                    var area = ChartSamples.curve(run.map { place($0, points[$0][keyPath: value]) })
                    edge.forEach { area.addLine(to: $0) }
                    area.closeSubpath()
                    band.addPath(area)
                }
            }
            context.fill(band, with: .color(blue.opacity(0.2)), style: FillStyle(eoFill: true))
            let line = LatencyPlot.trace(points.map(\.average), place)
            context.stroke(line, with: .color(blue), style: StrokeStyle(lineWidth: 1.5 * scale, lineCap: .round, lineJoin: .round))
            if let last = points.last?.average {
                let end = CGRect(origin: place(points.count - 1, last), size: .zero).insetBy(dx: -2.5 * scale, dy: -2.5 * scale)
                context.fill(Path(ellipseIn: end), with: .color(blue))
            }
            var bars = Path()
            bars.addRects(LatencyPlot.bars(points, in: size, scale: scale))
            context.fill(bars, with: .color(theme.color(.statusWarn).opacity(0.8)))
        }
    }
}

struct LatencySpark: View, Equatable {
    let values: [Float?]
    let theme: Theme

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool { lhs.values == rhs.values && lhs.theme == rhs.theme }

    var body: some View {
        let scale = CGFloat(theme.metrics.scale)
        Canvas { context, size in
            let inset = scale
            let line = LatencyPlot.trace(values) { index, value in
                CGPoint(x: LatencyPlot.x(index, of: values.count, width: size.width), y: inset + CGFloat(1 - value) * (size.height - 2 * inset))
            }
            context.stroke(line, with: .color(theme.color(.chartBlue)), style: StrokeStyle(lineWidth: 1.25 * scale, lineCap: .round, lineJoin: .round))
        }
        .frame(width: 56 * scale, height: 16 * scale)
        .accessibilityHidden(true)
    }
}

struct LatencyChartView: View {
    let chart: LatencyChart
    let label: String
    let value: String
    let identifier: String
    var height: CGFloat = 96
    var face = ThemeColorName.panel
    let read: @MainActor (UInt32) -> LatencyReading?
    @Environment(SettingsStore.self) private var settings
    @State private var index: Int?
    @FocusState private var focused: Bool
    @AccessibilityFocusState private var spoken: Bool

    var body: some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        let reading = index.flatMap { read(UInt32($0)) }
        LatencyCurve(chart: chart, theme: theme).equatable()
            .overlay { MonitorGrid(theme: theme, ticks: [chart.topText, chart.halfText], surface: face).equatable() }
            .overlay {
                GeometryReader { proxy in
                    let width = proxy.size.width
                    Color.clear
                        .contentShape(Rectangle())
                        .onContinuousHover { phase in
                            if case .active(let point) = phase, !chart.points.isEmpty { index = LatencyPlot.index(at: point.x, of: chart.points.count, width: width) }
                            else { index = nil }
                        }
                    if let index, let reading, chart.points.indices.contains(index) {
                        let x = LatencyPlot.x(index, of: chart.points.count, width: width)
                        marker(index, x: x)
                            .anchorPreference(key: LatencyTipKey.self, value: .bounds) { LatencyTip(anchor: $0, x: x, reading: reading) }
                    }
                }
            }
            .frame(height: height * scale)
            .padding(.top, 2 * scale)
            .focusable(interactions: .activate)
            .focused($focused)
            .focusEffectDisabled()
            .focusRing(focused, theme: theme, radius: CGFloat(theme.metrics.radiusMark))
            .onMoveCommand { direction in
                if direction == .left { step(-1) } else if direction == .right { step(1) }
            }
            .onChange(of: focused) { if !focused { index = nil } }
            .onChange(of: chart.step) { index = nil }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(reading.map { "\($0.time), \($0.facts.spoken)" } ?? value)
            .accessibilityAddTraits(.isImage)
            .accessibilityAdjustableAction { step($0 == .increment ? 1 : -1) }
            .accessibilityIdentifier(identifier)
            .accessibilityFocused($spoken)
            .onChange(of: spoken) { if !spoken { index = nil } }
    }

    private func step(_ offset: Int) {
        let sampled = chart.points.indices.filter { !chart.points[$0].gap }
        let next = offset < 0 ? sampled.last { $0 < index ?? .max } : sampled.first { $0 > index ?? -1 }
        if let next { index = next }
    }

    private func marker(_ index: Int, x: CGFloat) -> some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        return Canvas { context, size in
            let plot = MonitorGrid.plot(size: size, scale: scale)
            var line = Path()
            line.move(to: CGPoint(x: x, y: plot.minY))
            line.addLine(to: CGPoint(x: x, y: size.height))
            context.stroke(line, with: .color(theme.color(.textTertiary)), lineWidth: CGFloat(theme.metrics.separator))
            guard let center = LatencyPlot.marker(index, in: plot, of: chart) else { return }
            let dot = Path(ellipseIn: CGRect(origin: center, size: .zero).insetBy(dx: -3.5 * scale, dy: -3.5 * scale))
            context.fill(dot, with: .color(theme.color(.chartBlue)))
            context.stroke(dot, with: .color(theme.color(face)), lineWidth: 1.5 * scale)
        }
        .allowsHitTesting(false)
    }
}

struct LatencyTip {
    let anchor: Anchor<CGRect>
    let x: CGFloat
    let reading: LatencyReading
}

struct LatencyTipKey: PreferenceKey {
    static var defaultValue: LatencyTip? { nil }

    static func reduce(value: inout LatencyTip?, nextValue: () -> LatencyTip?) {
        value = value ?? nextValue()
    }
}

struct TipPlace: Layout {
    let point: CGPoint
    let gap: CGFloat
    var below = false

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let size = subviews[0].sizeThatFits(.unspecified)
        if below {
            let y = point.y + 2 * gap + size.height <= bounds.height ? point.y + 2 * gap : point.y - gap - size.height
            let x = max(0, min(point.x - size.width / 2, bounds.width - size.width))
            return subviews[0].place(at: CGPoint(x: bounds.minX + x.rounded(), y: bounds.minY + y.rounded()), proposal: .unspecified)
        }
        let right = point.x + gap + size.width <= bounds.width
        let x = right ? point.x + gap : max(0, point.x - gap - size.width)
        subviews[0].place(at: CGPoint(x: x, y: max(0, min(point.y, bounds.height - size.height))), proposal: .unspecified)
    }
}

struct TipFace: ViewModifier {
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        content
            .font(Font(theme.font(.small))).numeric()
            .fixedSize()
            .padding(.horizontal, theme.spacing(1)).padding(.vertical, theme.spacing(0))
            .background(theme.color(.panelRaised), in: shape)
            .overlay(shape.strokeBorder(theme.edge(theme.elevation.tooltip), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
            .elevated(theme.elevation.tooltip, theme: theme)
    }
}

struct LatencyTipLayer: View {
    let tip: LatencyTip
    let chart: CGRect
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        TipPlace(point: CGPoint(x: chart.minX + tip.x, y: chart.minY + 26 * CGFloat(theme.metrics.scale)), gap: theme.spacing(2)) {
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(3), verticalSpacing: 0) {
                Text(tip.reading.time).foregroundStyle(theme.color(.textEmphasis)).padding(.bottom, CGFloat(theme.metrics.scale))
                ForEach(tip.reading.facts, id: \.label) { fact in
                    GridRow {
                        Text(fact.label).foregroundStyle(theme.color(.textTertiary))
                        Text(fact.value.text).foregroundStyle(theme.color(fact.value.tone.color)).gridColumnAlignment(.trailing)
                    }
                }
            }
            .modifier(TipFace())
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}
