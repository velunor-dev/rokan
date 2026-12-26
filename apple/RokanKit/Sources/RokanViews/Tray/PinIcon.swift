// Menu bar monitoring icons. AppKit caches NSImage drawing handlers, so resolve appearance colors before capture.
// Quantize cache keys only, preserving distinct empty and full readings. Draw bars and arcs from the original
// permille values. Count the first draw once per icon even if AppKit rasterizes multiple representations.
import AppKit
import os
import RokanCore
import RokanKit

@MainActor struct PinIcon {
    let alert: NSColor

    struct Sample: Equatable {
        let metric: PinMetric
        var value: Int?
        let level: MonitorLevel

        init(metric: PinMetric, state: PinState, usage: HostUsage?) {
            self.metric = metric
            guard state == .live, let usage, usage.status == .live || usage.status == .slow else {
                value = nil
                level = .normal
                return
            }
            let (raw, level) = switch metric {
            case .cpu: (usage.cpu, usage.cpuLevel)
            case .memory: (usage.memory, usage.memoryLevel)
            case .disk: (usage.disk, usage.diskLevel)
            }
            value = raw.map(Int.init)
            self.level = raw == nil ? .normal : level
        }

        var percent: String { value.map { RokanCore.percent(permille: UInt16(clamping: $0)) } ?? "–" }
    }

    struct Inputs: Equatable {
        let state: PinState
        let style: PinStyle
        let samples: [Sample]
        let appearance: NSAppearance
        let alert: NSColor
    }

    func inputs(state: PinState, usage: HostUsage?, style: PinStyle, metrics: [PinMetric], appearance: NSAppearance) -> Inputs {
        let samples = metrics.prefix(style == .number ? 1 : metrics.count).map { metric in
            var sample = Sample(metric: metric, state: state, usage: usage)
            sample.value = sample.value.map { value in
                if value == 0 || value == 1000 { return value }
                let step = switch style {
                case .bars: (value * 28 + 500) / 1000
                case .number: Int(roundedPercent(permille: UInt16(clamping: value)))
                case .rings: value / 10
                }
                return step + 1
            }
            return sample
        }
        return Inputs(state: state, style: style, samples: samples, appearance: appearance, alert: alert)
    }

    func render(
        state: PinState, usage: HostUsage?, style: PinStyle, metrics: [PinMetric], appearance: NSAppearance,
        onDraw: (@Sendable () -> Void)? = nil
    ) -> NSImage {
        let samples = metrics.map { Sample(metric: $0, state: state, usage: usage) }
        return render(state: state, samples: samples, style: style, appearance: appearance, onDraw: onDraw)
    }

    func render(
        state: PinState, samples: [Sample], style: PinStyle, appearance: NSAppearance, onDraw: (@Sendable () -> Void)? = nil
    ) -> NSImage {
        var neutral = NSColor.black
        var alertColor = alert
        appearance.performAsCurrentDrawingAppearance {
            neutral = NSColor.labelColor.usingColorSpace(.sRGB)!
            alertColor = alert.usingColorSpace(.sRGB)!
        }
        let track = neutral.withAlphaComponent(neutral.alphaComponent * 0.25)
        let font = NSFont.monospacedSystemFont(ofSize: 11, weight: .regular)
        let width = style == .number ? ceil(("100%" as NSString).size(withAttributes: [.font: font]).width) : 18
        let firstDraw = onDraw.map { OSAllocatedUnfairLock(initialState: Optional($0)) }
        let image = NSImage(size: NSSize(width: width, height: 18), flipped: false) { [neutral, alertColor] rect in
            defer {
                let report = firstDraw?.withLock { action in
                    defer { action = nil }
                    return action
                }
                report?()
            }
            for (index, sample) in samples.enumerated() {
                let color = sample.level == .alert ? alertColor : neutral
                let fraction = CGFloat(sample.value ?? 0) / 1000
                switch style {
                case .bars:
                    let bar = NSRect(x: 1 + index * 6, y: 2, width: 4, height: 14)
                    if state != .live {
                        neutral.setStroke()
                        NSBezierPath(roundedRect: bar.insetBy(dx: 0.5, dy: 0.5), xRadius: 0.5, yRadius: 0.5).stroke()
                    } else {
                        track.setFill()
                        NSBezierPath(roundedRect: bar, xRadius: 1, yRadius: 1).fill()
                        if fraction > 0 {
                            color.setFill()
                            let fill = NSRect(origin: bar.origin, size: NSSize(width: 4, height: 14 * fraction))
                            NSBezierPath(roundedRect: fill, xRadius: 1, yRadius: 1).fill()
                        }
                    }
                case .rings:
                    let radius: CGFloat = [7.6, 5, 2.4][index]
                    let ring = NSBezierPath(ovalIn: NSRect(x: 9 - radius, y: 9 - radius, width: 2 * radius, height: 2 * radius))
                    ring.lineWidth = state == .live ? 1.8 : 1
                    (state == .live ? track : neutral).setStroke()
                    ring.stroke()
                    if fraction > 0 {
                        color.setStroke()
                        let arc = NSBezierPath()
                        arc.appendArc(withCenter: NSPoint(x: 9, y: 9), radius: radius, startAngle: 90,
                                      endAngle: 90 - 360 * fraction, clockwise: true)
                        arc.lineWidth = 1.8
                        arc.lineCapStyle = .round
                        arc.stroke()
                    }
                case .number:
                    let text = sample.percent as NSString
                    let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: color]
                    let size = text.size(withAttributes: attributes)
                    text.draw(at: NSPoint(x: (rect.width - size.width) / 2, y: (rect.height - size.height) / 2), withAttributes: attributes)
                    return true
                }
            }
            return true
        }
        image.isTemplate = false
        return image
    }

    static func shortName(_ name: String) -> String {
        name.count > 8 ? String(name.prefix(7)) + "…" : name
    }

    static func label(row: PinRow, ordinal: Int, locked: Bool, usage: HostUsage?, metrics: [PinMetric]) -> String {
        let name = locked ? labelCount(id: "ui-pin-ordinal", n: UInt32(ordinal)) : row.name
        let samples = metrics.lazy.map { Sample(metric: $0, state: row.state, usage: usage) }
        return label(name: name, state: row.state, samples: samples)
    }

    static func label(name: String, state: PinState, samples: some Sequence<Sample>) -> String {
        let readings = samples.map { "\(L($0.metric.titleID)) \($0.percent)" }
        return ([name, L(state.titleID)] + readings).joined(separator: ", ")
    }
}

extension PinState {
    var titleID: String {
        switch self {
        case .connecting: "ui-pin-connecting"
        case .live: "ui-host-status-connected"
        case .reconnecting: "ui-tray-reconnecting"
        case .needsTrust: "ui-pin-needs-trust"
        case .failed: "ui-failed"
        }
    }
}

extension PinMetric {
    var titleID: String {
        switch self {
        case .cpu: "ui-monitor-cpu"
        case .memory: "ui-monitor-memory"
        case .disk: "ui-pin-disk"
        }
    }
}
