#if ROKAN_MOCK
import AppKit
import Darwin
import RokanTerminal
import RokanViews

@MainActor final class Recorder: NSObject {
    var window: Range<TimeInterval> = 0..<0
    private(set) var frames: [TimeInterval] = []
    private(set) var phases: [FramePhases] = []
    private(set) var periods: [TimeInterval] = []
    private(set) var stamps: [TimeInterval] = []

    func drawn(since start: TimeInterval) {
        let now = CACurrentMediaTime()
        if window.contains(start), window.contains(now) { frames.append(now - start) }
    }

    func drawn(_ frame: FramePhases) {
        guard window.contains(frame.start), window.contains(frame.committed) else { return }
        frames.append(frame.committed - frame.start)
        phases.append(frame)
    }

    @objc func step(_ link: CADisplayLink) {
        guard window.contains(link.timestamp) else { return }
        periods.append(link.targetTimestamp - link.timestamp)
        stamps.append(link.timestamp)
    }
}

@MainActor final class Scroller: NSObject {
    let recorder = Recorder()
    private(set) var bottom = false
    private(set) var top = false
    private var turned = false
    private let table: NSTableView
    private let probe: HostTableProbe
    private let rows: Int
    private let end: Int
    private let start: TimeInterval
    private let speed: Double

    init(table: NSTableView, probe: HostTableProbe, rows: Int, end: Int, start: TimeInterval) {
        self.table = table
        self.probe = probe
        self.rows = rows
        self.end = end
        self.start = start
        speed = Double(rows) * table.rowHeight / 10
        recorder.window = start..<(start + 20)
    }

    @objc func step(_ link: CADisplayLink) {
        let began = CACurrentMediaTime()
        recorder.step(link)
        guard began >= start else { return }
        let elapsed = began - start
        let offset = (elapsed < 10 ? elapsed : max(0, 20 - elapsed)) * speed
        let last = rows - 1
        var row = min(last, Int(offset / table.rowHeight))
        if elapsed >= 10, !turned {
            turned = true
            row = last
        }
        probe.scroll(toDisplayRow: row)
        table.window?.displayIfNeeded()
        CATransaction.flush()
        recorder.drawn(since: began)
        let visible = table.rows(in: table.visibleRect)
        if NSLocationInRange(end, visible) { bottom = true }
        if bottom, visible.location == 0 { top = true }
    }
}

struct PinnedSampleTimingError: Error, CustomStringConvertible {
    let offset: TimeInterval
    var description: String {
        String(format: "CPU sample offset from deadline was %.3f ms (allowed 0...1000 ms)", offset * 1_000)
    }
}

extension Probe {
    nonisolated static func cpuField(_ percent: Double) -> String {
        metricField(percent, digits: 3)
    }

    nonisolated static func metricField(_ value: Double, digits: Int) -> String {
        let printed = String(format: "%.*f", digits, value)
        return Double(printed) == value.rounded(.up) && value < value.rounded(.up) ? String(value) : printed
    }
}

struct Sample {
    let cpu: Double
    let time: Double

    static func monotonicTime() -> TimeInterval {
        Double(clock_gettime_nsec_np(CLOCK_MONOTONIC)) / 1_000_000_000
    }

    init(now: () -> TimeInterval = Sample.monotonicTime) {
        var usage = rusage()
        getrusage(RUSAGE_SELF, &usage)
        let seconds = { (value: timeval) in Double(value.tv_sec) + Double(value.tv_usec) / 1_000_000 }
        cpu = seconds(usage.ru_utime) + seconds(usage.ru_stime)
        time = now()
    }

    func percent(since start: Sample) -> String {
        Probe.cpuField((cpu - start.cpu) / (time - start.time) * 100)
    }
}
#endif
