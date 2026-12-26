// Samples are evenly spaced and normalized to the visible axis. Keep the raw values so appending a
// point only changes the smoothing of the previous endpoint. Ticks run from the upper bound to zero.
// Monitor paths can end in a horizontal hold or a fraction of a sample. Preserve the hold and
// fade in smoothing with the visible fraction so clipping cannot produce a vertical stroke.
// Points that open with two zeros (see Chart.swift) keep the second one on the axis.
import RokanKit
import SwiftUI

struct ChartSamples {
    private(set) var values: [Double]

    init(_ values: [Double] = []) {
        self.values = values
    }

    mutating func append(_ sample: Double) {
        values.append(sample)
    }

    func curve(in rect: CGRect) -> Path {
        let n = values.count - 1
        return Self.curve(values.indices.map { i in
            let x = n > 0 ? rect.minX + CGFloat(i) * rect.width / CGFloat(n) : rect.maxX
            return CGPoint(x: x, y: rect.maxY - values[i] * rect.height)
        })
    }

    static func heights(_ points: [CGPoint], zeros: Bool = false) -> [CGFloat] {
        let last = points.count - 1
        return points.indices.map { i in
            let p = points[i]
            guard i > (zeros ? 1 : 0), i < last, p != points[i - 1], p != points[i + 1] else { return p.y }
            let before = points[i - 1], after = points[i + 1]
            let smooth = (before.y + 2 * p.y + after.y) / 4
            guard after.x == points[last].x else { return smooth }
            if after.y == p.y { return p.y }
            let fraction = min(1, (after.x - p.x) / (p.x - before.x))
            return p.y + (smooth - p.y) * fraction
        }
    }

    static func curve(_ points: [CGPoint], range: ClosedRange<Int>? = nil, zeros: Bool = false) -> Path {
        var path = Path()
        guard !points.isEmpty else { return path }
        let last = points.count - 1
        let y = heights(points, zeros: zeros)
        func slope(_ i: Int) -> CGFloat {
            let dx = points[i].x - points[i - 1].x
            return dx > 0 ? (y[i] - y[i - 1]) / dx : 0
        }
        let start = range?.lowerBound ?? 0, end = range?.upperBound ?? last
        path.move(to: CGPoint(x: points[start].x, y: y[start]))
        guard end > start else { return path }
        var tangent = slope(1)
        for i in max(1, start)...end {
            let x = points[i].x
            let dx = (x - points[i - 1].x) / 3
            let a = slope(i)
            let b = i == last || points[i] == points[i + 1] ? a : slope(i + 1)
            if i > 1, points[i - 1] == points[i - 2] { tangent = a }
            let next = a * b > 0 ? 2 * a * b / (a + b) : 0
            if i > start {
                path.addCurve(
                    to: CGPoint(x: x, y: y[i]),
                    control1: CGPoint(x: x - 2 * dx, y: y[i - 1] + tangent * dx),
                    control2: CGPoint(x: x - dx, y: y[i] - next * dx)
                )
            }
            tangent = next
        }
        return path
    }
}

struct SmoothAreaChart: View {
    let samples: ChartSamples
    var second: ChartSamples?
    var ticks: [String] = []
    var compact = false
    let label: String
    let value: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        ChartPlot(ticks: ticks) { rect in
            var traces = [ChartTrace(path: samples.curve(in: rect), start: rect.minX, color: .chartBlue)]
            if let second { traces.append(ChartTrace(path: second.curve(in: rect), start: rect.minX, color: .chartTeal)) }
            return traces
        }
        .frame(height: CGFloat(theme.metrics.chartHeight) - (compact ? theme.spacing(3) : 0))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(value)
        .accessibilityAddTraits(.isImage)
    }
}

struct ChartTrace {
    let path: Path
    let start: CGFloat
    let color: ThemeColorName
}

struct ChartPlot: View {
    let ticks: [String]
    let traces: (CGRect) -> [ChartTrace]

    static func grid(size: CGSize, scale: CGFloat) -> CGRect {
        CGRect(x: 0, y: 16 * scale, width: size.width, height: max(0, size.height - 18 * scale))
    }

    static func labelGap(scale: CGFloat) -> CGFloat { 4 * scale }

    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let inset = CGFloat(metrics.radiusBar)
        let grid = Color(nsColor: theme.nsColor(.hairline).withAlphaComponent(0.06))
        let font = Font(Theme.uiFont(family: theme.uiFamily, size: 11 * CGFloat(metrics.scale), weight: .regular))
        Canvas { context, size in
            let gap = Self.labelGap(scale: CGFloat(metrics.scale))
            let plot = ticks.count < 2
                ? CGRect(x: 0, y: inset, width: size.width, height: max(0, size.height - 2 * inset))
                : Self.grid(size: size, scale: CGFloat(metrics.scale))
            let top = plot.minY
            let lines = traces(plot)
            for line in lines where line.color == .chartBlue {
                guard let end = line.path.currentPoint, end.x > line.start else { continue }
                var area = line.path
                area.addLine(to: CGPoint(x: end.x, y: size.height))
                area.addLine(to: CGPoint(x: line.start, y: size.height))
                area.closeSubpath()
                context.fill(area, with: .color(theme.color(line.color).opacity(0.10)))
            }
            for i in 0..<max(1, ticks.count) {
                let y = ticks.isEmpty ? size.height / 2 : top + plot.height * CGFloat(i) / CGFloat(max(1, ticks.count - 1))
                var guide = Path()
                guide.move(to: CGPoint(x: 0, y: y))
                guide.addLine(to: CGPoint(x: plot.width, y: y))
                context.stroke(guide, with: .color(grid), lineWidth: CGFloat(metrics.separator))
            }
            for line in lines {
                let ink = GraphicsContext.Shading.color(theme.color(line.color))
                context.stroke(line.path, with: ink, lineWidth: inset * 0.75)
                if let end = line.path.currentPoint {
                    let radius = inset * 1.25
                    context.fill(Path(ellipseIn: CGRect(origin: end, size: .zero).insetBy(dx: -radius, dy: -radius)), with: ink)
                }
            }
            let labels = ticks.dropLast().map { context.resolve(Text($0).font(font)) }
            for (i, var label) in labels.enumerated() {
                let y = top + plot.height * CGFloat(i) / CGFloat(labels.count) - gap
                let x = theme.spacing(3)
                var outline = label
                outline.shading = .color(theme.color(.panel))
                for dx in -1...1 {
                    for dy in -1...1 {
                        context.draw(outline, at: CGPoint(x: x + CGFloat(dx), y: y + CGFloat(dy)), anchor: .bottomLeading)
                    }
                }
                label.shading = .color(theme.color(.textTertiary))
                context.draw(label, at: CGPoint(x: x, y: y), anchor: .bottomLeading)
            }
        }
    }
}
