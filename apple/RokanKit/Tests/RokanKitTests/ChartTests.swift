// Tests chart geometry, transitions and redraws. Clear pending display work before checking invalidation
// so an earlier update cannot mask a missed redraw.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension Fixture {
    static func chartMotion() async throws -> Motion {
        let fixture = try await make(.firstRun)
        defer { fixture.model.shutdown() }
        return Motion(tokens: fixture.model.settings.theme.motion, policy: .focused, reduceMotion: false)
    }
}

@MainActor struct ChartTests {
    private let size = CGSize(width: 300, height: 100)

    private func chart(
        _ times: [UInt64], _ values: [Double?], gaps: [Bool]? = nil, top: Double = 10, below: [Double?]? = nil
    ) -> Chart {
        Chart(
            times: times, gaps: gaps ?? times.map { _ in false }, end: 1_000_000, window: 300_000, top: top,
            above: [Chart.Series(values: values, color: .text, dashed: false)],
            below: below.map { [Chart.Series(values: $0, color: .statusInfo, dashed: false)] } ?? []
        )
    }

    private func segments(_ chart: Chart, down: Bool = false) -> [[CGPoint]] {
        Chart.segments(chart, series: down ? chart.below[0] : chart.above[0], in: size, down: down)
    }

    @Test func remoteChartsHaveTickInkOnTheFirstFrameAndAfterSeeding() async throws {
        let (fixture, stores) = try await Fixture.stores(.overview)
        defer { fixture.model.shutdown() }
        try #require(await fixture.app.mockOverview())
        let monitor = stores.monitor
        let connection = Fixture.Showcase.hosts[0]
        monitor.claim(UUID().uuidString, connection: connection)
        try await fixture.waitUntil(seconds: 8) { monitor.points.last?.rx == 1_200_000 && monitor.points.last?.written == 2 << 20 }
        let theme = fixture.model.settings.theme
        let target = SessionTarget.ssh(connection: connection, name: "web")
        func live() throws -> MonitorDisplay.Live {
            let state = MonitorPanel.display(focused: target, store: monitor).state
            guard case .live(let live) = state else { return try #require(nil as MonitorDisplay.Live?, "\(state)") }
            return live
        }
        func grids(_ live: MonitorDisplay.Live) -> some View {
            VStack(spacing: 0) {
                MonitorGrid(theme: theme, ticks: MonitorGrid.percent, animate: true).equatable()
                MonitorGrid(theme: theme, ticks: live.networkAxis, animate: true).equatable()
                MonitorGrid(theme: theme, ticks: live.ioAxis, animate: true).equatable()
            }.background(theme.color(.panel))
        }
        let first = try live()
        #expect(first.networkAxis == ["1.5M", "0.75M"])
        #expect(first.ioAxis == ["3M", "1.5M"])
        let hosting = NSHostingView(rootView: grids(first))
        hosting.sizingOptions = []
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 120, height: 264), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = hosting
        defer { withExtendedLifetime(window) {} }
        func check(_ stage: String) throws {
            hosting.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            CATransaction.flush()
            let image = try #require(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: image)
            let scale = image.pixelsWide / 120
            for (name, y) in [("CPU", 8), ("network", 96), ("network half", 137), ("IO", 184), ("IO half", 225)] {
                var ink = 0
                for row in y * scale..<(y + 8) * scale {
                    for x in 8 * scale..<55 * scale where image.colorAt(x: x, y: row) != image.colorAt(x: 0, y: row) {
                        ink += 1
                    }
                }
                #expect(ink > 20 * scale, "\(stage) \(name)")
            }
        }
        try check("first")
        try await Task.sleep(for: .milliseconds(100))
        monitor.seedChartHistory()
        let seeded = try live()
        #expect(seeded.networkAxis == first.networkAxis)
        #expect(seeded.ioAxis == ["5M", "2.5M"])
        let motion = Motion(tokens: theme.motion, policy: .focused, reduceMotion: false)
        withAnimation(motion.move(motion.tokens.chartScale)) { hosting.rootView = grids(seeded) }
        try check("seeded")
        try await Task.sleep(for: .seconds(motion.tokens.chartScale / 2))
        try check("middle")
        try await Task.sleep(for: .milliseconds(200))
        try check("settled")
    }

    @Test func tickHasOpaquePanelBackingAndSinglePassInk() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let font = Theme.uiFont(family: theme.uiFamily, size: 10, weight: .regular)
        func pixels(_ view: some View) throws -> NSBitmapImageRep {
            let renderer = ImageRenderer(content: view.frame(width: 64, height: 40))
            renderer.scale = 2
            return NSBitmapImageRep(cgImage: try #require(renderer.cgImage))
        }
        for tick in ["1M", "300K", "0.5M"] {
            let grid = try pixels(MonitorGrid(theme: theme, ticks: [tick]))
            let single = try pixels(Canvas { context, size in
                var label = context.resolve(Text(verbatim: tick).font(Font(font).monospacedDigit()))
                label.shading = .color(theme.color(.textTertiary))
                let top = 8 + font.capHeight - label.firstBaseline(in: size)
                context.draw(label, at: CGPoint(x: 8, y: top), anchor: .topLeading)
            }.background(theme.color(.panel)))
            #expect(grid.colorAt(x: 10, y: 22)?.alphaComponent == 0)
            #expect(grid.colorAt(x: 14, y: 22)?.alphaComponent == 1)
            let panel = single.colorAt(x: 14, y: 22)
            #expect(grid.colorAt(x: 14, y: 22) == panel)
            for y in 17..<Int(2 * (8 + font.capHeight)) {
                let ink = (16..<96).filter { single.colorAt(x: $0, y: y) != panel }
                #expect(ink.allSatisfy { grid.colorAt(x: $0, y: y) == single.colorAt(x: $0, y: y) })
            }
        }
    }

    @Test func theSlideRetainsSamplesTrimmedFromLiveHistory() throws {
        let old = chart([700_000, 701_000, 999_000, 1_000_000], [2, 4, 6, 8])
        let next = Chart(
            times: [701_000, 999_000, 1_000_000, 1_001_000], gaps: old.gaps, end: 1_001_000, window: old.window, top: 10,
            above: [.init(values: [4, 6, 8, 9], color: .text, dashed: false)], below: []
        )
        let slide = try #require(ChartSlide(old, next, start: .now))
        let frame = slide.frame(at: slide.start.addingTimeInterval(0.5))
        let lines = Chart.segments(slide.plot, series: slide.plot.above[0], in: size, down: false, frame: frame)
        #expect(lines.first?.first == CGPoint(x: 0, y: 30))
    }

    @Test(arguments: [1, 3])
    func interruptedSlidesKeepTheVisibleLeftEdge(interruptions: Int) throws {
        let samples: [UInt64] = [0, 1200, 1800, 2800, 3800, 4800, 300_000, 301_800, 302_800, 303_800, 304_800]
        func history(_ index: Int) -> Chart {
            let end = samples[index]
            let times = samples.filter { $0 >= end - 300_000 && $0 <= end }
            let values = times.map { Double($0 % 10_000) / 1000 }
            return Chart(times: times, gaps: times.map { _ in false }, end: end, window: 300_000, top: 10,
                         above: [.init(values: values, color: .chartBlue, dashed: false)], below: [])
        }
        var slide = try #require(ChartSlide(history(6), history(7), start: Date(timeIntervalSinceReferenceDate: 0)))
        for i in 7..<(7 + interruptions) {
            let now = slide.start.addingTimeInterval(i == 7 ? 1 : 0.5)
            let current = slide.frame(at: now)
            let before = Chart.segments(slide.plot, series: slide.plot.above[0], in: size, down: false, frame: current)
            let next = try #require(ChartSlide(history(i), history(i + 1), start: now, previous: slide))
            let after = Chart.segments(next.plot, series: next.plot.above[0], in: size, down: false, frame: next.frame(at: now))
            #expect(next.frame(at: now.addingTimeInterval(0.5)).end == current.end + 500)
            #expect(next.frame(at: now.addingTimeInterval(30)).end == next.to.end)
            #expect(next.origin == slide.origin)
            #expect(next.from.end == current.end)
            #expect(before.first?.first?.x == 0)
            #expect(after.first?.first == before.first?.first)
            slide = next
        }
    }

    @Test func clippingDoesNotBridgeAGapOrMissingValue() {
        let source = chart([699_000, 701_000, 999_000], [1, 3, 4], gaps: [false, true, false])
        let frame = ChartFrame(chart([700_000, 999_000], [1, 4]))
        for value in [source, chart([699_000, 700_000, 701_000, 999_000], [1, nil, 3, 4])] {
            let lines = Chart.segments(value, series: value.above[0], in: size, down: false, frame: frame)
            #expect(lines.first?.first == CGPoint(x: 1, y: 30))
        }
    }

    @Test(arguments: [60_000, 1_800_000] as [UInt64], [false, true])
    func onlyClosedBucketsReachTheEdge(step: UInt64, local: Bool) throws {
        let rig = MonitorRig()
        let connection = local ? rig.store.localId : "c"
        let target: SessionTarget = local ? .local : .ssh(connection: connection, name: "web")
        let boundary = step * 3
        let samples = [
            point(step, read: 30, readMax: 100), point(step * 2, read: 40, readMax: 80),
            point(boundary, read: 80, readMax: 90),
        ]
        rig.store.tier = step == 60_000 ? .hour : .day
        rig.seed(connection, seq: boundary / 1000, points: samples)
        func current() throws -> Chart {
            let display = MonitorPanel.display(focused: target, store: rig.store)
            guard case .live(let live) = display.state else { return try #require(nil as Chart?, "\(display.state)") }
            return live.ioChart
        }
        let history = try current()
        #expect(history.times == [step, step * 2, boundary])
        #expect(history.above[0].values == [30, 40, 80])
        #expect(history.above[1].values == [100, 80, 90])
        let lines = Chart.segments(history, series: history.above[0], in: size, down: false, frame: ChartFrame(history))
        let points = try #require(lines.last)
        try #require(points.count == 3)
        #expect(points[2].x - points[1].x == points[1].x - points[0].x)
        #expect(points.last == CGPoint(x: size.width, y: 80))
        func refresh(_ seq: UInt64, _ points: [MonitorPoint]) throws -> Chart {
            rig.stub.script {
                $0.hosts = [host(connection, seq: seq)]
                $0.histories = [MonitorHistory(points: points, cursor: seq)]
            }
            rig.notify()
            return try current()
        }
        let closing = (boundary + step) / 1000
        let before = try refresh(closing - 1, samples)
        #expect(before.above == history.above)
        let next = try refresh(closing + 1, samples + [point(boundary + step, read: 0, readMax: 0)])
        #expect(next.top == 100)
        #expect(next.above[0].values == [30, 40, 80, 0])
        #expect(next.times.last == boundary + step)
        let start = Date(timeIntervalSince1970: 0)
        let slide = try #require(ChartSlide(before, next, start: start))
        func edge(_ seconds: Double) throws -> CGPoint {
            let frame = slide.frame(at: start.addingTimeInterval(seconds))
            let segments = Chart.segments(slide.plot, series: slide.plot.above[0], in: size, down: false, frame: frame, animate: true)
            return try #require(segments.last?.last)
        }
        #expect(try edge(0) == CGPoint(x: size.width, y: 80))
        #expect(try edge(1) == CGPoint(x: size.width, y: 40))
        #expect(try edge(2) == CGPoint(x: size.width, y: 0))
    }

    @Test(arguments: [1_000, 60_000, 1_800_000] as [UInt64])
    func aHeldValueStaysFlatAfterSmoothing(step: UInt64) throws {
        let history = Chart(times: [0, step, 2 * step], gaps: [false, false, false], end: 2 * step + 1,
                            window: 300 * step, top: 100, above: [.init(values: [30, 40, 80], color: .chartBlue, dashed: false)], below: [])
        let lines = Chart.segments(history, series: history.above[0], in: size, down: false, frame: ChartFrame(history), animate: true)
        let points = try #require(lines.last)
        var heights = [CGFloat]()
        ChartSamples.curve(points).forEach { element in
            if case let .curve(to, first, second) = element {
                heights += [first.y, second.y, to.y]
            }
        }
        #expect(Array(heights.suffix(4)) == [80, 80, 80, 80])
    }

    @Test func theFirstMillisecondOfASlideDoesNotBendThePreviousSample() throws {
        let old = chart([700_000, 999_000, 1_000_000], [3, 4, 8])
        let next = Chart(times: old.times + [1_001_000], gaps: old.gaps + [false], end: 1_001_000, window: old.window,
                         top: 10, above: [.init(values: [3, 4, 8, 9], color: .chartBlue, dashed: false)], below: [])
        let start = Date(timeIntervalSince1970: 0)
        let slide = try #require(ChartSlide(old, next, start: start))
        let frame = slide.frame(at: start.addingTimeInterval(0.001))
        let lines = Chart.segments(next, series: next.above[0], in: size, down: false, frame: frame, animate: true)
        let points = try #require(lines.last)
        let curve = ChartSamples.curve(points)
        var ends = [CGPoint]()
        curve.forEach { if case let .curve(to, _, _) = $0 { ends.append(to) } }
        try #require(ends.count == 3)
        #expect(abs(ends[1].y - 80) < 0.02)
        #expect(abs(ends[2].y - 80.01) < 0.001)
        #expect(ends[2].x == size.width)
    }

    @Test func theLastReadingReachesTheEdgeUnlessABucketIsMissing() {
        var history = chart([700_000, 940_000], [1, 4])
        func end() -> CGPoint? {
            Chart.segments(history, series: history.above[0], in: size, down: false, frame: ChartFrame(history)).last?.last
        }
        #expect(end() == CGPoint(x: 300, y: 40))
        history.bucketWidth = 60_000
        #expect(end() == CGPoint(x: 240, y: 40))
    }

    @Test func theNewPointSlidesInAsTheAxisEasesIndependently() async throws {
        let motion = try await Fixture.chartMotion()
        let old = chart([700_000, 701_000, 999_000, 1_000_000], [1, 2, 2, 4])
        let next = Chart(
            times: old.times + [1_001_000], gaps: old.gaps + [false], end: 1_001_000, window: old.window, top: 20,
            above: [.init(values: [1, 2, 2, 4, 8], color: .chartBlue, dashed: false)], below: []
        )
        let start = Date(timeIntervalSince1970: 0)
        let slide = try #require(ChartSlide(old, next, start: start, motion: motion))
        let middle = slide.frame(at: start.addingTimeInterval(motion.tokens.chartScale / 2))
        #expect(slide.keyTimes(from: start).contains(motion.tokens.chartScale))
        #expect(abs(slide.frame(at: start.addingTimeInterval(motion.tokens.chartScale)).top - next.top) < 0.0001)
        #expect(abs(middle.top - 15.96) < 0.01)
        let frame = slide.frame(at: start.addingTimeInterval(0.5))
        #expect(frame.end == 1_000_500)
        #expect(frame.top == next.top)
        let lines = Chart.segments(next, series: next.above[0], in: size, down: false, frame: frame)
        let points = try #require(lines.last)
        #expect(points.first == CGPoint(x: 0, y: 7.5))
        #expect(points.last == CGPoint(x: 300, y: 30))
        #expect(points.dropLast().last?.x == 299.5)
        #expect(slide.frame(at: start.addingTimeInterval(1)).end == Double(next.end))
        #expect(ChartSlide(next, old, start: start) == nil)
        #expect(ChartSlide(next, next, start: start) == nil)
    }

    @Test(arguments: [60_000, 1_800_000] as [UInt64])
    func bucketUpdatesSlideWithinAndAcrossBuckets(bucket: UInt64) throws {
        func history(_ end: UInt64) -> Chart {
            let times = (0...end / bucket).map { $0 * bucket }
            return Chart(times: times, gaps: times.map { _ in false }, end: end, window: bucket == 60_000 ? 3_600_000 : 86_400_000,
                         top: 10, above: [.init(values: times.map { _ in 5 }, color: .text, dashed: false)], below: [])
        }
        let start = Date(timeIntervalSince1970: 0)
        let end = 2 * bucket
        let old = history(end - 1500)
        let same = history(end - 500)
        let slide = try #require(ChartSlide(old, same, start: start))
        let now = start.addingTimeInterval(0.5)
        let next = try #require(ChartSlide(same, history(end + 500), start: now, previous: slide))
        #expect(next.frame(at: now).end == Double(end - 1000))
        #expect(next.frame(at: start.addingTimeInterval(1)).end == Double(end - 500))
        #expect(next.frame(at: start.addingTimeInterval(4)).end == Double(end + 500))
    }

    @Test func aScaleChangeAcrossAGapDoesNotSlideTime() async throws {
        let motion = try await Fixture.chartMotion()
        let old = chart([999_000, 1_000_000], [1, 2])
        let after = Chart(
            times: [999_000, 1_000_000, 1_006_000], gaps: [false, false, true], end: 1_006_000, window: old.window, top: 20,
            above: [.init(values: [1, 2, 14], color: .chartBlue, dashed: false)], below: []
        )
        let start = Date(timeIntervalSinceReferenceDate: 0)
        let slide = try #require(ChartSlide(old, after, start: start, motion: motion))
        let middle = slide.frame(at: start.addingTimeInterval(motion.tokens.chartScale / 2))
        #expect(middle.end == Double(after.end))
        #expect(abs(middle.top - 15.96) < 0.01)
        #expect(Chart.segments(after, series: after.above[0], in: size, down: false, frame: middle).map(\.count) == [2, 1])
    }

    @Test func aGapNeverSlidesOrJoinsSamples() {
        let old = chart([999_000, 1_000_000], [1, 2])
        let after = Chart(
            times: [999_000, 1_000_000, 1_006_000], gaps: [false, false, true], end: 1_006_000, window: old.window, top: 10,
            above: [.init(values: [1, 2, 0], color: .chartBlue, dashed: false)], below: []
        )
        #expect(ChartSlide(old, after, start: .now) == nil)
        let lines = Chart.segments(after, series: after.above[0], in: size, down: false, frame: ChartFrame(after))
        #expect(lines.map(\.count) == [2, 1])
        #expect(lines.last?.last == CGPoint(x: 300, y: 0))
    }

    @Test func animationKeepsMatchingPathsAcrossBothEdgesAndGaps() {
        let source = chart([699_000, 701_000, 999_000, 1_000_000, 1_001_000], [1, 3, 4, 6, 8],
                           gaps: [false, false, true, false, false])
        let frame = ChartFrame(chart([700_000, 1_000_000], [1, 4]))
        let lines = Chart.segments(source, series: source.above[0], in: size, down: false, frame: frame, animate: true)
        #expect(lines.map(\.count) == [2, 3])
        #expect(lines.first?.first == CGPoint(x: 0, y: 20))
        #expect(lines.last?.last == CGPoint(x: 300, y: 60))
        #expect(lines.last?.dropLast().last == lines.last?.last)
    }

    @Test(arguments: [
        ("live", nil, false, []), ("without a first rate", nil, false, [nil]), ("a peak", nil, true, []),
        ("hourly", 60_000, false, []),
    ] as [(String, UInt64?, Bool, [Double?])])
    func theEmptyStartRisesIntoTheFirstReading(name: String, bucket: UInt64?, dashed: Bool, missing: [Double?]) async throws {
        try await withPlot { show in
            let step = bucket ?? 1000
            func history(_ count: UInt64) -> Chart {
                let times = (0..<count + UInt64(missing.count)).map { 1_797_000_000_000 + $0 * step }
                let values = missing + (0..<count).map { [8, 4, 6][Int($0) % 3] }
                return Chart(times: times, gaps: times.indices.map { $0 == 0 }, end: times.last!, window: 100 * step, top: 10,
                             above: [.init(values: values, color: .chartBlue, dashed: dashed)], below: [], bucketWidth: bucket)
            }
            let plot = MonitorGrid.plot(size: size, scale: 1)
            let width = size.width / 100
            func check(_ path: CGPath, end: Double) throws {
                var moves = 0
                var ends = [CGPoint]()
                Path(path).forEach { element in
                    switch element {
                    case .move(let to): (moves, ends) = (moves + 1, ends + [to])
                    case .curve(let to, _, _): ends.append(to)
                    default: Issue.record("\(name): \(element)")
                    }
                }
                #expect(moves == 1, "\(name)")
                try #require(ends.count > 3)
                #expect(ends[0] == .zero, "\(name)")
                #expect(abs(ends[1].x - (size.width - (end + 1) * width)) < 0.001 && ends[1].y == 0, "\(name)")
                #expect(abs(ends[2].x - ends[1].x - width) < 0.001, "\(name)")
                #expect(abs(ends[2].y - plot.height * 0.5) < 0.001, "\(name)")
            }
            let still = try show(history(2), false)
            try check(try #require(still.first { $0.strokeColor != nil }?.path), end: 1)
            let blank = CGPoint(x: size.width - 2 * width - 1, y: 1)
            for shape in still where shape.fillColor != nil {
                #expect(shape.path?.contains(blank) == false, "\(name)")
            }
            let sliding = try show(history(3), true)
            let stroke = try #require(sliding.first { $0.strokeColor != nil })
            let animation = try #require(stroke.animation(forKey: "path") as? CAKeyframeAnimation)
            let paths = try #require(animation.values as? [CGPath])
            #expect(Set(paths.map { path in
                var count = 0
                path.applyWithBlock { _ in count += 1 }
                return count
            }).count == 1, "\(name)")
            try check(try #require(paths.first), end: 1)
            try check(try #require(paths.last), end: 2)
        }
    }

    @Test func aLongStartMovesWithTheInterior() async throws {
        try await withPlot { show in
            func history(_ count: UInt64) -> Chart {
                let times = (0..<count).map { 1_797_000_000_000 + $0 * 1000 }
                return Chart(times: times, gaps: times.indices.map { $0 == 0 }, end: times.last!, window: 100_000, top: 10,
                             above: [.init(values: times.map { _ in 8 }, color: .text, dashed: false)], below: [])
            }
            _ = try show(history(40), true)
            let shapes = try show(history(41), true)
            let body = try #require(shapes.first)
            #expect(body.animation(forKey: "position.x") != nil)
            #expect(abs(try #require(body.path).boundingBoxOfPath.minX - (size.width - 41 * 3)) < 0.001)
            #expect(try #require(body.path).boundingBoxOfPath.minY == 0)
            let edge = try #require(shapes.dropFirst().first)
            let paths = try #require((edge.animation(forKey: "path") as? CAKeyframeAnimation)?.values as? [CGPath])
            #expect(paths.allSatisfy { $0.boundingBoxOfPath.minX == 0 })
        }
    }

    @Test func aTrimmedHistoryHasNoEmptyStart() async throws {
        try await withPlot { show in
            let times = (1...300).map { UInt64($0) * 1000 }
            let history = Chart(times: times, gaps: times.map { _ in false }, end: 300_000, window: 300_000, top: 10,
                                above: [.init(values: times.map { _ in 5 }, color: .chartBlue, dashed: false)], below: [])
            for shape in try show(history, true).prefix(2) {
                #expect(shape.path?.boundingBoxOfPath.minX == 1)
            }
        }
    }

    @Test func backfillReplacesAnActiveSlide() async throws {
        try await withPlot { show in
            func history(_ seconds: ClosedRange<Int>) -> Chart {
                let times = seconds.map { UInt64($0) * 1000 }
                return Chart(times: times, gaps: times.indices.map { $0 == 0 }, end: times.last!, window: 300_000, top: 10,
                             above: [.init(values: times.map { _ in 5 }, color: .chartBlue, dashed: false)], below: [])
            }
            _ = try show(history(300...300), true)
            let sliding = try show(history(300...301), true)
            #expect(sliding.last?.animation(forKey: "position.y")?.preferredFrameRateRange == MotionPolicy.scrollRate)
            let filled = try show(history(1...301), true)
            #expect(filled.allSatisfy { $0.animationKeys() == nil })
            #expect(filled.first?.path?.boundingBoxOfPath.minX == 0)
        }
    }

    private func withPlot(_ body: ((Chart, Bool) throws -> [CAShapeLayer]) throws -> Void) async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let view = LivePlot.PlotView(frame: NSRect(origin: .zero, size: size))
        let window = NSWindow(contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = view
        defer { withExtendedLifetime(window) {} }
        try body { chart, animate in
            view.update(LivePlot(chart: chart, theme: fixture.model.settings.theme, animate: animate))
            view.layoutSubtreeIfNeeded()
            return try #require(view.layer?.sublayers as? [CAShapeLayer])
        }
    }

    @Test func livePathsInterpolateUntilMotionIsDisabled() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let view = LivePlot.PlotView(frame: NSRect(origin: .zero, size: size))
        let window = NSWindow(contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = view
        defer { withExtendedLifetime(window) {} }
        let old = chart([700_000, 999_000, 1_000_000], [2, 4, 6])
        let new = Chart(times: old.times + [1_001_000], gaps: old.gaps + [false], end: 1_001_000,
                        window: old.window, top: 10, above: [.init(values: [2, 4, 6, 8], color: .text, dashed: false)], below: [])
        func update(_ value: Chart, animate: Bool) {
            view.update(LivePlot(chart: value, theme: theme, animate: animate))
            view.layoutSubtreeIfNeeded()
        }
        update(old, animate: true)
        let stroke = try #require(view.layer?.sublayers?.first)
        update(new, animate: true)
        #expect(view.layer?.sublayers?.first === stroke)
        let animation = try #require(view.layer?.sublayers?.first?.animation(forKey: "path") as? CAKeyframeAnimation)
        let paths = try #require(animation.values as? [CGPath])
        #expect(animation.duration > 0 && animation.duration <= 1)
        #expect(paths.count >= 2)
        let dots = try #require(view.layer?.sublayers?.last?.animation(forKey: "position.y") as? CAKeyframeAnimation)
        let markers = try #require(dots.values as? [NSNumber])
        let dot = try #require((view.layer?.sublayers?.last as? CAShapeLayer)?.path?.boundingBoxOfPath)
        #expect(dot.width == 5 && dot.midX == size.width)
        #expect(markers.count == paths.count)
        #expect(dots.keyTimes == animation.keyTimes)
        for (path, position) in zip(paths, markers) {
            #expect(abs(position.doubleValue - size.height / 2 + dot.midY - path.currentPoint.y) < 0.0001)
        }
        let first = try #require(paths.first).boundingBoxOfPath
        let last = try #require(paths.last).boundingBoxOfPath
        #expect(first.maxY.isFinite && last.maxY.isFinite)
        #expect(first.maxY < last.maxY)
        update(new, animate: false)
        #expect(view.layer?.sublayers?.allSatisfy { $0.animationKeys() == nil } == true)
        update(chart([], []), animate: false)
        #expect((view.layer?.sublayers?.first as? CAShapeLayer)?.path?.boundingBoxOfPath == CGRect(x: 0, y: 0, width: size.width, height: 0))
    }

    @Test func liveHistoryMovesWithoutMorphingTheWholeCurve() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let view = LivePlot.PlotView(frame: NSRect(origin: .zero, size: size))
        let window = NSWindow(contentRect: view.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = view
        defer { withExtendedLifetime(window) {} }
        func update(_ second: Int, top: Double = 10, motion: MotionPolicy = .focused) {
            let times = (second - 299...second).map { 1_797_000_000_000 + UInt64($0) * 1000 }
            let chart = Chart(times: times, gaps: times.map { _ in false }, end: times[299], window: 300_000, top: top,
                              above: [.init(values: times.map { Double($0 % 7) }, color: .text, dashed: false)], below: [])
            view.update(LivePlot(chart: chart, theme: fixture.model.settings.theme, animate: true, motion: motion))
            view.layoutSubtreeIfNeeded()
        }
        update(300)
        update(301)
        let body = try #require(view.layer?.sublayers?.first as? CAShapeLayer)
        let translation = try #require(body.animation(forKey: "position.x") as? CAKeyframeAnimation)
        #expect(translation.preferredFrameRateRange == MotionPolicy.scrollRate)
        #expect(body.speed == 0)
        let x = try #require(translation.values as? [NSNumber])
        let distance = try #require(x.first).doubleValue - (try #require(x.last)).doubleValue
        #expect(abs(distance / translation.duration - size.width / 300) < 0.001)
        #expect(body.animation(forKey: "path") == nil)
        let edge = try #require(view.layer?.sublayers?[1] as? CAShapeLayer)
        let ends = try #require(edge.animation(forKey: "path") as? CAKeyframeAnimation)
        #expect(ends.preferredFrameRateRange == MotionPolicy.scrollRate)
        #expect(edge.speed == 0)
        let path = try #require((ends.values as? [CGPath])?.last)
        #expect(path.currentPoint.x == size.width)
        let grid = MonitorGrid.plot(size: size, scale: CGFloat(fixture.model.settings.theme.metrics.scale))
        #expect(abs(path.currentPoint.y - Double(1_797_000_301_000 % 7) / 10 * grid.height) < 0.0001)
        #expect(body.contentsScale == window.backingScaleFactor)
        #expect(body.rasterizationScale == window.backingScaleFactor)
        update(301, motion: .unfocused)
        let paused = try #require(body.animation(forKey: "position.x") as? CAKeyframeAnimation)
        #expect(paused.preferredFrameRateRange == MotionPolicy.backgroundRate)
        #expect(body.speed == 0)
        #expect(paused.duration <= translation.duration)
        update(301)
        let resumed = try #require(body.animation(forKey: "position.x"))
        #expect(resumed.preferredFrameRateRange == MotionPolicy.scrollRate)
        #expect(body.speed == 0)
        #expect(resumed.duration <= paused.duration)
        update(302, top: 20)
        let scale = try #require(body.animation(forKey: "path"))
        #expect(scale.duration > 0 && scale.duration <= fixture.model.settings.theme.motion.chartScale)
        #expect(scale.preferredFrameRateRange == .default)
        #expect(body.speed == 1)
        let scaling = try #require(body.animation(forKey: "position.x"))
        var pace = Pace()
        try await fixture.waitUntil {
            pace.tick()
            view.layoutSubtreeIfNeeded()
            let sliding = body.animation(forKey: "position.x")
            return sliding?.preferredFrameRateRange == MotionPolicy.scrollRate || sliding == nil && pace.stalled
        }
        if let steady = body.animation(forKey: "position.x") { // a slide that ends during a stall is gone
            #expect(abs((steady.beginTime + steady.duration) - (scaling.beginTime + scaling.duration)) < 0.01)
            #expect(body.speed == 0)
        }
        update(302, top: 20, motion: .hidden)
        #expect(body.animationKeys() == nil)
    }

    @Test(arguments: [
        ("points land by time", [700_000, 850_000, 1_000_000], [1, 1, 1], nil, [[0, 150, 300]]),
        ("a gap breaks the line", [700_000, 800_000, 900_000, 1_000_000], [1, 1, 1, 1], [false, false, true, false], [[0, 100], [200, 300]]),
        ("a missing value breaks the line", [700_000, 800_000, 900_000, 1_000_000], [1, nil, 1, 1], nil, [[200, 300]]),
        ("one point draws no line", [1_000_000], [1], nil, []),
        ("no points draw nothing", [], [], nil, []),
        ("points before the window are left out", [600_000, 700_000, 800_000, 900_000], [1, 1, 1, 1], nil, [[0, 100, 200]]),
        ("a point after the end sits on the edge", [700_000, 900_000, 1_100_000], [1, 1, 1], nil, [[0, 200, 300]]),
    ] as [(String, [UInt64], [Double?], [Bool]?, [[CGFloat]])])
    func linesFollowTheSamples(name: String, times: [UInt64], values: [Double?], gaps: [Bool]?, x: [[CGFloat]]) {
        #expect(segments(chart(times, values, gaps: gaps)).map { $0.map(\.x) } == x, "\(name)")
    }

    @Test func aRecentHistoryEndsAtItsLastSample() {
        let recent = Chart.recent(above: [Chart.Series(values: [nil, 1, 2, 2], color: .textSecondary, dashed: false)])
        #expect((recent.times, recent.end, recent.window, recent.top) == ([0, 1, 2, 3], 3, 2, 2.4))
        let lines = Chart.segments(recent, series: recent.above[0], in: size, down: false)
        #expect(lines.map { $0.map(\.x) } == [[0, 150, 300]])
        #expect(Chart.recent(above: []).times.isEmpty)
    }

    @Test(arguments: [
        ("values above the top are clamped", [5, 20], 10), ("a zero top still has a scale", [0.5, 2], 0),
    ] as [(String, [Double?], Double)])
    func linesScaleToTheTop(name: String, values: [Double?], top: Double) {
        #expect(segments(chart([900_000, 1_000_000], values, top: top)).map { $0.map(\.y) } == [[50, 100]], "\(name)")
    }

    @Test func theLowerThirdHoldsHalfTheTop() {
        let split = chart([900_000, 1_000_000], [5, 10], below: [2.5, 5])
        let base: CGFloat = 100 / 3
        #expect(Chart.baseline(split, height: 100) == base)
        #expect(Chart.baseline(chart([], []), height: 100) == 0)
        let close = { (a: [[CGPoint]], b: [CGFloat]) in a.count == 1 && zip(a[0].map(\.y), b).allSatisfy { abs($0 - $1) < 1e-9 } }
        #expect(close(segments(split), [base * 2, 100]))
        #expect(close(segments(split, down: true), [base / 2, 0]))
    }

    private func shown(_ theme: Theme) -> (ChartView, NSWindow) {
        let view = ChartView()
        let frame = NSWindow(
            contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false
        )
        frame.contentView = view
        view.theme = theme
        view.chart = chart([900_000, 1_000_000], [1, 2])
        view.displayIfNeeded()
        return (view, frame)
    }

    @Test func equalContentDoesNotRedraw() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (view, frame) = shown(fixture.model.settings.theme)
        #expect(!view.needsDisplay)
        view.chart = chart([900_000, 1_000_000], [1, 2])
        #expect(!view.needsDisplay)
        view.chart = chart([900_000, 1_000_000], [1, 3])
        #expect(view.needsDisplay)
        withExtendedLifetime(frame) {}
    }

    @Test func aHiddenChartDrawsWhenRevealed() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (view, frame) = shown(fixture.model.settings.theme)
        let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        let context = try #require(NSGraphicsContext(bitmapImageRep: bitmap))
        let pixels = try #require(bitmap.bitmapData)
        func draws() -> Bool {
            let bytes = UnsafeMutableBufferPointer(start: pixels, count: bitmap.bytesPerRow * bitmap.pixelsHigh)
            bytes.update(repeating: 0)
            NSGraphicsContext.saveGraphicsState()
            defer { NSGraphicsContext.restoreGraphicsState() }
            NSGraphicsContext.current = context
            view.draw(view.bounds)
            return bytes.contains { $0 != 0 }
        }
        view.visible = false
        view.chart = chart([900_000, 1_000_000], [1, 3])
        view.displayIfNeeded()
        #expect(!view.needsDisplay)
        #expect(!draws())
        view.visible = true
        #expect(view.needsDisplay)
        #expect(draws())
        withExtendedLifetime(frame) {}
    }

    @Test func aThemeChangeRedraws() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (view, frame) = shown(fixture.model.settings.theme)
        #expect(!view.needsDisplay)
        var snapshot = fixture.app.settings().theme()
        snapshot.colors = snapshot.colors.map { ThemeColor(name: $0.name, hex: "#000000", alpha: $0.alpha) }
        view.theme = Theme(snapshot)
        #expect(view.needsDisplay)
        withExtendedLifetime(frame) {}
    }
}
