// One clock advances the live edge at real speed across arrivals. Re-anchor only after running out
// of samples, so delayed data never moves the viewport backward or skips the first frame.
// Project timestamps onto the entire tier window from the first sample. A live line runs along zero from the
// left edge to its first reading, whether nothing was taken before it or it is no longer kept: two zeros join it,
// one left of every frame and one a sample interval ahead of the reading. The second zero is never smoothed, so
// the line stays on the axis up to it. A break between two readings stays empty. A history that
// begins in the window starts with a gap. One that was only cut to its limit does not, reaches the left edge and keeps
// its first sample as it is.
// Backfills replace the plot immediately, even during an interrupted slide.
// An interrupted slide continues from its current frame. Keep the visible prefix and one
// preceding sample for clipping, even when several slides overlap.
// Gaps and missing values split the paths before smoothing. A lone point can still mark the latest value.
// Translate the interior and interpolate the edges where clipping changes tangents.
// Only a scale change morphs the moving interior.
// For short, dashed or disconnected traces interpolate matching paths. Repeat clipped endpoints
// so every frame retains one vertex per sample, including samples outside either edge.
// Reuse shape layers in draw order. A gap or tier change can give a layer a different
// role, so reset stroke, dash and slide state on each commit.
// Swap tick text at the dimmest point of one layer. Crossfading two layers ghosts the digits,
// and fading all the way out leaves both tick labels blank at the midpoint.
// ChartBox keeps the static AppKit renderer for compact histories, including split baselines.
// Hold the last closed bucket horizontally until the next closes, never across a missing bucket.
// A new bucket replaces a held interval, so reveal its height over the slide as well as clipping it.
// All parts of the plot share a clock, including clipping, reveals and markers.
// Only an axis transition uses the focused display rate before resuming the slide.
// Off focus, settle the scale immediately and advance scrolling on half-second ticks.
// Switching back rebuilds the remaining keyframes at the original slide's current time.
import AppKit
import Combine
import RokanCore
import RokanKit
import SwiftUI

struct Chart: Equatable {
    struct Series: Equatable {
        let values: [Double?]
        let color: ThemeColorName
        let dashed: Bool
    }

    let times: [UInt64]
    let gaps: [Bool]
    let end: UInt64
    let window: UInt64
    private(set) var top: Double
    let above: [Series]
    let below: [Series]
    var bucketWidth: UInt64?

    func start(of series: Series) -> (reading: Int, zero: Double)? {
        guard gaps.first == true, let reading = zip(times, series.values).enumerated().first(where: { $0.element.1 != nil })?.offset
        else { return nil }
        return (reading, gaps[reading] ? Double(times[reading]) - Double(bucketWidth ?? 1000) : Double(times[reading - 1]))
    }

    static func segments(
        _ chart: Chart, series: Series, in size: CGSize, down: Bool, frame: ChartFrame? = nil, animate: Bool = false
    ) -> [[CGPoint]] {
        let scale = frame?.top ?? chart.top
        let top = scale > 0 ? scale : 1
        let base = baseline(chart, height: size.height)
        let span = Double(chart.window)
        let reach = down ? base - size.height : size.height - base
        var lines: [[CGPoint]] = []
        var line: [CGPoint] = []
        let count = min(chart.times.count, chart.gaps.count, series.values.count)
        line.reserveCapacity(count + 2)
        let start = frame.flatMap { _ in chart.start(of: series) }
        for i in 0..<count {
            let at = chart.times[i], value = series.values[i]
            if chart.gaps[i] || value == nil {
                lines.append(line)
                line = []
            }
            guard let value else { continue }
            if let frame, let start, start.reading == i {
                let x = size.width * CGFloat((start.zero - (frame.end - span)) / span)
                line = [CGPoint(x: min(x, 0) - 1, y: base), CGPoint(x: x, y: base)]
            }
            let offset = frame.map { Double(at) - ($0.end - span) } ?? (span - Double(chart.end - min(at, chart.end)))
            let x = size.width * CGFloat(offset / span)
            var y = base + reach * CGFloat(min(value, top) / top)
            if let frame, frame.reveal < 1, at == chart.times.last, let previous = line.last {
                y = previous.y + (y - previous.y) * frame.reveal
            }
            line.append(CGPoint(x: x, y: min(max(y, 0), size.height)))
        }
        if frame != nil, let at = chart.times.last, at < chart.end,
           chart.end - at < (chart.bucketWidth ?? .max), let last = line.last {
            line.append(CGPoint(x: max(size.width, last.x), y: last.y))
        }
        lines.append(line)
        return lines.compactMap { points in
            guard points.count > (frame == nil ? 1 : 0) else { return nil }
            guard let first = points.firstIndex(where: { $0.x >= 0 }),
                  let last = points.lastIndex(where: { $0.x <= size.width }) else { return animate ? points : nil }
            if first == 0, last == points.count - 1 { return points }
            var visible = Array(points[first..<(last + 1)])
            func crossing(_ i: Int, _ x: CGFloat) -> CGPoint {
                let a = points[i], b = points[i + 1]
                return CGPoint(x: x, y: a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x))
            }
            if first > 0, animate || points[first].x > 0 {
                let edge = points[first].x > 0 ? crossing(first - 1, 0) : points[first]
                visible.insert(contentsOf: repeatElement(edge, count: animate ? first : 1), at: 0)
            }
            if last + 1 < points.count, animate || points[last].x < size.width {
                let edge = points[last].x < size.width ? crossing(last, size.width) : points[last]
                visible += repeatElement(edge, count: animate ? points.count - last - 1 : 1)
            }
            return visible.count > (frame == nil ? 1 : 0) ? visible : nil
        }
    }

    static func recent(above: [Series], below: [Series] = []) -> Chart {
        let series = above + below
        let count = series.map(\.values.count).max() ?? 0
        let first = series.compactMap { $0.values.firstIndex { $0 != nil } }.min() ?? 0
        let top = series.flatMap(\.values).compactMap(\.self).max() ?? 0
        return Chart(
            times: (0..<count).map(UInt64.init), gaps: Array(repeating: false, count: count), end: UInt64(max(count, 1) - 1),
            window: UInt64(max(count - first - 1, 1)), top: top * 1.2, above: above, below: below
        )
    }

    func scaled(to top: Double) -> Chart {
        var chart = self
        chart.top = top
        return chart
    }

    static func baseline(_ chart: Chart, height: CGFloat) -> CGFloat {
        chart.below.isEmpty ? 0 : height / 3
    }
}

final class ChartView: NSView {
    var chart: Chart? {
        didSet { if chart != oldValue { needsDisplay = true } }
    }

    var theme: Theme? {
        didSet { if theme != oldValue { needsDisplay = true } }
    }

    var visible = true {
        didSet { if visible && !oldValue { needsDisplay = true } }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        clipsToBounds = true
        setAccessibilityElement(true)
        setAccessibilityRole(.image)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard visible, let theme, let chart else { return }
        let pixel = 1 / (window?.backingScaleFactor ?? 1)
        let inside = { (y: CGFloat) in min(max(y, pixel / 2), self.bounds.height - pixel / 2) }
        let line = { (y: CGFloat, color: ThemeColorName) in
            let path = NSBezierPath()
            path.move(to: NSPoint(x: 0, y: inside(y)))
            path.line(to: NSPoint(x: self.bounds.width, y: inside(y)))
            path.lineWidth = pixel
            theme.nsColor(color).setStroke()
            path.stroke()
        }
        let base = Chart.baseline(chart, height: bounds.height)
        let guides = chart.below.isEmpty ? [bounds.height / 2, bounds.height] : [0, (base + bounds.height) / 2, bounds.height]
        guides.forEach { line($0, .hairline) }
        line(base, .border)
        for (series, down) in chart.above.map({ ($0, false) }) + chart.below.map({ ($0, true) }) {
            let color = theme.nsColor(series.color)
            for points in Chart.segments(chart, series: series, in: bounds.size, down: down) {
                let stroke = NSBezierPath()
                stroke.move(to: points[0])
                points.dropFirst().forEach(stroke.line(to:))
                if !series.dashed {
                    let area = stroke.copy() as! NSBezierPath
                    area.line(to: NSPoint(x: points[points.count - 1].x, y: base))
                    area.line(to: NSPoint(x: points[0].x, y: base))
                    area.close()
                    color.withAlphaComponent(0.12).setFill()
                    area.fill()
                }
                stroke.lineWidth = pixel
                stroke.lineJoinStyle = .round
                if series.dashed { stroke.setLineDash([theme.spacing(1), theme.spacing(1)], count: 2, phase: 0) }
                color.setStroke()
                stroke.stroke()
            }
        }
    }
}

struct ChartBox: NSViewRepresentable {
    let chart: Chart
    let label: String
    let value: String
    let identifier: String
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var windowState

    func makeNSView(context: Context) -> ChartView {
        ChartView()
    }

    func updateNSView(_ view: ChartView, context: Context) {
        view.theme = settings.theme
        view.visible = windowState.visible
        view.chart = chart
        view.setAccessibilityLabel(label)
        view.setAccessibilityValue(value)
        view.setAccessibilityIdentifier(identifier)
    }
}

struct ChartFrame {
    let end: Double
    let top: Double
    var reveal: Double = 1

    init(_ chart: Chart, top: Double? = nil) {
        end = Double(chart.end)
        self.top = top ?? chart.top
    }

    init(from: ChartFrame, to: ChartFrame, edge: Double, scaleProgress: Double) {
        end = min(to.end, max(from.end, edge))
        let slide = to.end > from.end ? (end - from.end) / (to.end - from.end) : 1
        reveal = from.reveal + (1 - from.reveal) * slide
        top = from.top + (to.top - from.top) * scaleProgress
    }
}

struct ChartSlide {
    let plot: Chart
    let start: Date
    let from: ChartFrame
    let to: ChartFrame
    let origin: Date
    let firstEnd: Double
    var duration: TimeInterval { (to.end - from.end) / 1000 }
    var scale: (duration: TimeInterval, curve: UnitCurve)?
    var scaleDuration: TimeInterval { scale?.duration ?? 0 }

    init?(_ old: Chart, _ new: Chart, start: Date, previous: ChartSlide? = nil, motion: Motion? = nil) {
        guard old.window == new.window, new.end >= old.end,
              let earliest = old.times.first, let first = new.times.first, first >= earliest else { return nil }
        let continuous = new.gaps.last == false && old.times.last.map(new.times.contains) == true
        guard new.top != old.top || (continuous && (new.end > old.end || previous != nil)) else { return nil }
        self.start = start
        var current = previous?.frame(at: start) ?? ChartFrame(old)
        if let last = old.times.last, last < old.end, last != new.times.last {
            current.reveal = 0
        }
        from = continuous ? current : ChartFrame(new, top: current.top)
        to = ChartFrame(new)
        if let motion, motion.enabled, from.top != to.top {
            scale = (motion.tokens.chartScale, motion.tokens.moveCurve.unitCurve)
        }
        if let previous, from.end < previous.to.end {
            origin = previous.origin
            firstEnd = previous.firstEnd
        } else {
            origin = start
            firstEnd = from.end
        }
        let source = previous?.plot ?? old
        guard to.end > from.end, let count = source.times.firstIndex(of: first), count > 0 else {
            plot = new
            return
        }
        let left = from.end - Double(new.window)
        let prefix = (source.times[..<count].lastIndex { Double($0) <= left } ?? 0)..<count
        func joined(_ previous: [Chart.Series], _ current: [Chart.Series]) -> [Chart.Series] {
            zip(previous, current).map { before, after in
                Chart.Series(values: before.values[prefix] + after.values, color: after.color, dashed: after.dashed)
            }
        }
        plot = Chart(
            times: source.times[prefix] + new.times, gaps: source.gaps[prefix] + new.gaps, end: new.end,
            window: new.window, top: new.top, above: joined(source.above, new.above), below: joined(source.below, new.below),
            bucketWidth: new.bucketWidth
        )
    }

    func frame(at now: Date) -> ChartFrame {
        let progress = scale.map { $0.curve.value(at: min(1, max(0, now.timeIntervalSince(start) / $0.duration))) } ?? 1
        return ChartFrame(from: from, to: to, edge: firstEnd + now.timeIntervalSince(origin) * 1000, scaleProgress: progress)
    }

    func interior(for series: Chart.Series) -> ClosedRange<Int>? {
        guard !series.dashed, plot.bucketWidth == nil, series.values.count == plot.times.count, plot.gaps.count == plot.times.count,
              let first = series.values.firstIndex(where: { $0 != nil }),
              !plot.gaps.dropFirst(first + 1).contains(true), !series.values[first...].contains(nil),
              let left = plot.times[first...].firstIndex(where: { Double($0) >= to.end - Double(plot.window) }),
              let right = plot.times.lastIndex(where: { Double($0) <= from.end }) else { return nil }
        let zero = plot.start(of: series)?.zero
        let zeros = zero == nil ? 0 : 2
        let start = if let zero, zero >= to.end - Double(plot.window) { 1 } else { left == first && zero == nil ? 0 : left - first + zeros + 2 }
        let end = right - first + zeros - 2
        return end >= 2 && start < end ? start...end : nil
    }

    func keyTimes(from now: Date) -> [TimeInterval] {
        let elapsed = now.timeIntervalSince(start)
        let edge = frame(at: now).end
        var times: Set<TimeInterval> = [0]
        if let scale {
            for step in 1...6 {
                let t = scale.duration * Double(step) / 6
                if t > elapsed { times.insert(t - elapsed) }
            }
        }
        for t in plot.times where Double(t) > edge && t < plot.end {
            times.insert((Double(t) - edge) / 1000)
        }
        if duration > elapsed { times.insert(duration - elapsed) }
        return times.sorted()
    }
}

struct LivePlot: NSViewRepresentable {
    let chart: Chart
    let theme: Theme
    let animate: Bool
    var motion: MotionPolicy = .focused

    func makeNSView(context: Context) -> PlotView { PlotView() }

    func updateNSView(_ view: PlotView, context: Context) {
        view.update(self)
    }

    final class PlotView: NSView {
        private var input: LivePlot?
        fileprivate var slide: ChartSlide?
        private var renderedBounds: CGRect?
        private var shapes: [CAShapeLayer] = []
        private static let ticks = Timer.publish(every: MotionPolicy.interval, on: .main, in: .common).autoconnect().share()
        private static let scrollTicks = Timer.publish(every: 1 / Double(MotionPolicy.scrollRate.maximum), on: .main, in: .common).autoconnect().share()
        private var pacing: AnyCancellable?
        private var scrolling: AnyCancellable?

        private func step() {
            if renderedBounds == nil {
                needsLayout = true
                layoutSubtreeIfNeeded()
                return
            }
            let time = CACurrentMediaTime()
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            for shape in shapes { shape.timeOffset = time }
            if let slide, Date.now.timeIntervalSince(slide.start) >= slide.duration { scrolling = nil }
            CATransaction.commit()
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            updateScale()
        }

        override func viewDidChangeBackingProperties() {
            super.viewDidChangeBackingProperties()
            updateScale()
        }

        private func updateScale() {
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            shapes.forEach(setScale)
            CATransaction.commit()
        }

        private func setScale(_ shape: CAShapeLayer) {
            let scale = window?.backingScaleFactor ?? 1
            shape.contentsScale = scale
            shape.rasterizationScale = scale
        }

        func update(_ next: LivePlot) {
            if let old = input, old.chart == next.chart, old.theme == next.theme,
               old.animate == next.animate, old.motion == next.motion { return }
            let paced = next.animate && next.motion == .unfocused
            let wasPaced = pacing != nil
            if paced != wasPaced {
                pacing = paced ? Self.ticks.sink { [weak self] _ in self?.step() } : nil
            }
            if !next.animate || next.motion == .hidden {
                slide = nil
            } else if let old = input, old.chart != next.chart {
                let now = Date.now
                if let previous = slide, now.timeIntervalSince(previous.start) >= max(previous.scaleDuration, previous.duration) {
                    slide = nil
                }
                let motion = Motion(tokens: next.theme.motion, policy: next.motion, reduceMotion: !next.animate)
                slide = ChartSlide(old.chart, next.chart, start: now, previous: slide, motion: motion)
            } else if paced {
                slide?.scale = nil
            }
            scrolling = nil
            input = next
            renderedBounds = nil
            if next.motion == .hidden {
                for shape in shapes { shape.removeAllAnimations() }
                return
            }
            if paced && wasPaced { return }
            wantsLayer = true
            needsLayout = true
        }

        override func layout() {
            super.layout()
            guard let input, input.motion != .hidden, let layer, !bounds.isEmpty, renderedBounds != bounds || shapes.first?.superlayer !== layer else { return }
            renderedBounds = bounds
            let theme = input.theme
            let inset = CGFloat(theme.metrics.radiusBar)
            let grid = MonitorGrid.plot(size: bounds.size, scale: CGFloat(theme.metrics.scale))
            let chart = slide?.plot ?? input.chart
            let now = Date.now
            let mediaTime = CACurrentMediaTime()
            let times = slide?.keyTimes(from: now) ?? [0]
            let frames = times.map { slide?.frame(at: now.addingTimeInterval($0)) ?? ChartFrame(chart) }
            #if canImport(RokanMock)
            WindowState.plotCommits += 1
            #endif
            CATransaction.begin()
            CATransaction.setDisableActions(true)
            defer { CATransaction.commit() }
            layer.masksToBounds = true
            var used = 0
            let duration = times.last ?? 0
            let keyTimes = duration > 0 ? times.map { NSNumber(value: $0 / duration) } : []
            let final = frames[frames.count - 1]
            let remaining = slide.map { $0.scaleDuration - now.timeIntervalSince($0.start) } ?? 0
            let scaleEnd = frames[0].top == final.top ? 0 : times.lastIndex { $0 <= remaining } ?? 0
            let rate = input.motion.chartRate(scrolling: scaleEnd == 0)
            scrolling = nil
            if rate == MotionPolicy.scrollRate, duration > 0 {
                scrolling = Self.scrollTicks.sink { [weak self] _ in self?.step() }
            } else if input.motion == .focused, scaleEnd > 0, remaining < duration {
                scrolling = Just(()).delay(for: .seconds(remaining), scheduler: RunLoop.main).sink { [weak self] in
                    self?.renderedBounds = nil
                    self?.needsLayout = true
                }
            }
            for series in chart.above {
                let color = theme.nsColor(series.color).cgColor
                let middle = duration > 0 ? slide?.interior(for: series) : nil
                let empty = !series.values.contains { $0 != nil }
                let zeros = chart.start(of: series) != nil
                var strokes = [CGPath](), areas = [CGPath](), dots = [CGPath]()
                var bodies = [CGPath](), fills = [CGPath]()
                for (index, frame) in frames.enumerated() {
                    let segments = Chart.segments(chart, series: series, in: grid.size, down: false, frame: frame, animate: true)
                    let stroke = CGMutablePath(), area = CGMutablePath(), dot = CGMutablePath()
                    if empty { stroke.addLines(between: [.zero, CGPoint(x: grid.width, y: 0)]) }
                    for (part, points) in segments.enumerated() {
                        let zeros = zeros && part == 0
                        func trace(_ path: Path, from x: CGFloat, stroke: CGMutablePath, area: CGMutablePath) {
                            guard let end = path.currentPoint else { return }
                            stroke.addPath(path.cgPath)
                            if !series.dashed, series.color == .chartBlue {
                                area.addPath(path.cgPath)
                                area.addLine(to: CGPoint(x: end.x, y: 0))
                                area.addLine(to: CGPoint(x: x, y: 0))
                                area.closeSubpath()
                            }
                        }
                        if let middle {
                            let a = middle.lowerBound, b = middle.upperBound
                            if index <= scaleEnd {
                                let body = CGMutablePath(), fill = CGMutablePath()
                                let offset = grid.width * (frame.end - final.end) / Double(chart.window)
                                let path = ChartSamples.curve(points, range: middle, zeros: zeros)
                                    .applying(CGAffineTransform(translationX: offset, y: 0))
                                trace(path, from: points[a].x + offset, stroke: body, area: fill)
                                bodies.append(body)
                                fills.append(fill)
                            }
                            if a > 0 {
                                let prefix = Array(points.prefix(a + 4))
                                trace(ChartSamples.curve(prefix, range: 0...a, zeros: zeros), from: prefix[0].x, stroke: stroke, area: area)
                            }
                            let tail = Array(points[(b - 2)...])
                            trace(ChartSamples.curve(tail, range: 2...(tail.count - 1)), from: points[b].x, stroke: stroke, area: area)
                        } else if points.count > 1 {
                            trace(ChartSamples.curve(points, zeros: zeros), from: points[0].x, stroke: stroke, area: area)
                        }
                        if !series.dashed, let end = points.last, end.x == grid.width {
                            let r = inset * 1.25
                            dot.addEllipse(in: CGRect(origin: end, size: .zero).insetBy(dx: -r, dy: -r))
                        }
                    }
                    strokes.append(stroke)
                    areas.append(area)
                    dots.append(dot)
                }
                func draw(_ paths: [CGPath], fill: CGColor?, moving: Bool = false, marker: Bool = false) {
                    guard let last = paths.last, !last.isEmpty else { return }
                    if used == shapes.count { shapes.append(CAShapeLayer()) }
                    let shape = shapes[used]
                    used += 1
                    if shape.superlayer !== layer { layer.addSublayer(shape) }
                    shape.frame = bounds
                    shape.path = last
                    shape.fillColor = fill
                    shape.strokeColor = fill == nil ? color : nil
                    shape.lineWidth = inset * 0.75
                    shape.lineDashPattern = series.dashed ? Array(repeating: NSNumber(value: Double(theme.spacing(0))), count: 2) : nil
                    shape.shouldRasterize = moving && scaleEnd == 0
                    setScale(shape)
                    shape.removeAllAnimations()
                    shape.speed = rate == .default ? 1 : 0
                    shape.timeOffset = rate == .default ? 0 : mediaTime
                    guard duration > 0, !paths.contains(where: \.isEmpty) else { return }
                    func animate(_ key: String, _ values: [Any], until end: Int) {
                        guard end > 0 else { return }
                        let animation = CAKeyframeAnimation(keyPath: key)
                        animation.values = values
                        animation.preferredFrameRateRange = rate
                        animation.beginTime = mediaTime
                        animation.duration = times[end]
                        animation.keyTimes = end == times.count - 1 ? keyTimes : times[...end].map { NSNumber(value: $0 / times[end]) }
                        shape.add(animation, forKey: key)
                    }
                    if moving {
                        let positions = frames.map { bounds.midX + grid.width * (final.end - $0.end) / Double(chart.window) }
                        animate("position.x", positions, until: frames.count - 1)
                        animate("path", paths, until: scaleEnd)
                    } else if marker {
                        let positions = paths.map { bounds.midY + $0.boundingBox.midY - last.boundingBox.midY }
                        animate("position.y", positions, until: frames.count - 1)
                    } else {
                        animate("path", paths, until: frames.count - 1)
                    }
                }
                draw(fills, fill: color.copy(alpha: 0.10), moving: true)
                draw(areas, fill: color.copy(alpha: 0.10))
                draw(bodies, fill: nil, moving: true)
                draw(strokes, fill: nil)
                draw(dots, fill: color, marker: true)
            }
            while shapes.count > used { shapes.removeLast().removeFromSuperlayer() }
        }
    }
}

#if canImport(RokanMock)
extension WindowState {
    public static func isSliding(_ view: NSView, unfocused: Bool) -> Bool {
        guard let plot = view as? LivePlot.PlotView, !plot.visibleRect.isEmpty,
              let slide = plot.slide, slide.frame(at: .now).end < slide.to.end else { return false }
        return plot.layer?.sublayers?.contains { shape in
            guard let animation = shape.animation(forKey: "position.x") ?? shape.animation(forKey: "path") else { return false }
            return (animation.preferredFrameRateRange == MotionPolicy.backgroundRate) == unfocused
        } == true
    }
}
#endif

struct AreaChart: View {
    let chart: Chart
    let height: CGFloat
    let label: String
    let value: String
    let identifier: String
    var axis = MonitorGrid.percent
    @Environment(WindowState.self) private var window
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @State private var inView = false
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let animate = window.visible && inView && !reduceMotion && !ShotMotion.active
        LivePlot(chart: chart, theme: theme, animate: animate, motion: window.motion)
            .overlay { MonitorGrid(theme: theme, ticks: axis, animate: animate, motion: window.motion).equatable() }
            .frame(maxWidth: .infinity)
            .frame(height: height)
            .padding(.top, 2 * CGFloat(theme.metrics.scale))
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(label)
            .accessibilityValue(value)
            .accessibilityAddTraits(.isImage)
            .accessibilityIdentifier(identifier)
            .onGeometryChange(for: Bool.self) { proxy in
                guard let viewport = proxy.bounds(of: .scrollView) else { return true }
                return viewport.intersects(CGRect(origin: .zero, size: proxy.size))
            } action: { inView = $0 }
    }
}

struct MonitorGrid: View, Equatable {
    static let percent = ["100%"]
    let theme: Theme
    let ticks: [String]
    var animate = false
    var motion: MotionPolicy = .focused
    var surface = ThemeColorName.panel
    @State private var outgoing: [String]?

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.theme == rhs.theme && lhs.ticks == rhs.ticks && lhs.animate == rhs.animate && lhs.motion == rhs.motion && lhs.surface == rhs.surface
    }

    static func plot(size: CGSize, scale: CGFloat) -> CGRect {
        CGRect(x: 0, y: 6 * scale, width: size.width, height: max(0, size.height - 6 * scale))
    }

    static func guides(in plot: CGRect) -> [CGFloat] { [plot.minY, plot.midY] }

    var body: some View {
        let scale = CGFloat(theme.metrics.scale)
        let font = Theme.digits(10 * scale)
        let labels = (outgoing ?? ticks).map { Text(verbatim: $0).font(Font(font)) }
        ZStack {
            Canvas { context, size in
                let guides = Self.guides(in: Self.plot(size: size, scale: scale))
                for y in guides {
                    var line = Path()
                    line.move(to: CGPoint(x: 0, y: y))
                    line.addLine(to: CGPoint(x: size.width, y: y))
                    context.stroke(line, with: .color(theme.color(.text).opacity(0.12)), lineWidth: CGFloat(theme.metrics.separator))
                }
                for (label, y) in zip(labels, guides) {
                    let width = context.resolve(label).measure(in: size).width
                    guard width > 0 else { continue }
                    let face = CGRect(x: 8 * scale, y: y + 2 * scale, width: width, height: font.capHeight + 2 * scale)
                    let backing = Path(roundedRect: face.insetBy(dx: -2 * scale, dy: 0), cornerRadius: 2 * scale)
                    context.fill(backing, with: .color(theme.color(surface)))
                }
            }
            Canvas { context, size in
                let guides = Self.guides(in: Self.plot(size: size, scale: scale))
                for (text, y) in zip(labels, guides) {
                    var label = context.resolve(text)
                    label.shading = .color(theme.color(.textTertiary))
                    let top = y + 2 * scale + font.capHeight - label.firstBaseline(in: size)
                    context.draw(label, at: CGPoint(x: 8 * scale, y: top), anchor: .topLeading)
                }
            }
            .opacity(outgoing == nil ? 1 : 0.7)
        }
        .onChange(of: ticks) { old, _ in
            let transition = Motion(tokens: theme.motion, policy: motion, reduceMotion: !animate)
            guard outgoing == nil, let animation = transition.move(transition.tokens.chartScale / 2) else { return }
            withAnimation(animation) {
                outgoing = old
            } completion: {
                withAnimation(animation) { outgoing = nil }
            }
        }
        .onChange(of: motion) { _, _ in outgoing = nil }
        .onChange(of: animate) { _, _ in outgoing = nil }
        .accessibilityHidden(true)
    }
}
