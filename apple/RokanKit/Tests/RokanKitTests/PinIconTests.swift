import AppKit
import RokanCore
@testable import RokanViews
import Testing

@MainActor struct PinIconTests {
    private let icon = PinIcon(alert: .systemRed)
    private let metrics: [PinMetric] = [.cpu, .memory, .disk]

    private func reading(_ cpu: UInt16? = 500, status: MonitorStatus = .live) -> HostUsage {
        HostUsage(connection: "a", status: status, cpu: cpu, memory: 1000, disk: nil, cpuLevel: .high,
                  memoryLevel: .alert, diskLevel: .normal, cpuReadingLevel: .alert,
                  memoryReadingLevel: .normal, diskReadingLevel: .normal, cpuText: "", memoryText: "", diskText: "",
                  loadText: "", networkText: "", uptimeText: "", latency: nil, latencyText: "", osText: "",
                  osShortText: "", distroId: "", kernelText: "", note: "")
    }

    private func bitmap(_ usage: HostUsage?) -> NSBitmapImageRep {
        let appearance = NSAppearance(named: .aqua)!
        var result: NSBitmapImageRep!
        appearance.performAsCurrentDrawingAppearance {
            let image = icon.render(state: .live, usage: usage, style: .bars, metrics: metrics, appearance: appearance)
            #expect(!image.isTemplate)
            let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(image.size.width * 4), pixelsHigh: 72,
                                          bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                          colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
            NSGraphicsContext.saveGraphicsState()
            let graphics = NSGraphicsContext(bitmapImageRep: bitmap)!
            NSGraphicsContext.current = graphics
            graphics.cgContext.scaleBy(x: 4, y: 4)
            image.draw(in: NSRect(origin: .zero, size: image.size))
            NSGraphicsContext.restoreGraphicsState()
            result = bitmap
        }
        return result
    }

    private func pixel(_ bitmap: NSBitmapImageRep, _ x: CGFloat, _ yFromBottom: CGFloat) -> NSColor {
        bitmap.colorAt(x: Int(x * 4), y: 71 - Int(yFromBottom * 4))!.usingColorSpace(.sRGB)!
    }

    @Test func onlyAlertMetricUsesAlertColour() {
        let image = bitmap(reading(1000))
        let cpu = pixel(image, 3, 6), memory = pixel(image, 9, 6)
        #expect(cpu.alphaComponent > 0.6 && abs(cpu.redComponent - cpu.greenComponent) < 0.05)
        #expect(memory.redComponent - memory.greenComponent > 0.4)
    }

    @Test func tracksOnlyWithoutReadingOrWhenPaused() {
        for usage in [nil, reading(status: .paused), reading(status: .starting), reading(status: .unsupported)] {
            #expect((0.12...0.3).contains(pixel(bitmap(usage), 3, 4).alphaComponent))
        }
    }

    @Test func cacheIgnoresSubpixelChangesAndUndrawnMetrics() {
        let appearance = NSAppearance(named: .aqua)!
        func inputs(_ usage: HostUsage, _ style: PinStyle) -> PinIcon.Inputs {
            icon.inputs(state: .live, usage: usage, style: style, metrics: metrics, appearance: appearance)
        }
        for style: PinStyle in [.bars, .rings, .number] {
            #expect(inputs(reading(500), style) == inputs(reading(501), style))
            #expect(inputs(reading(500), style) != inputs(reading(600), style))
        }
        var changed = reading()
        changed.memory = 0
        #expect(inputs(reading(), .number) == inputs(changed, .number))
        #expect(inputs(reading(), .bars) != inputs(changed, .bars))
    }

    @Test func cacheSeparatesEndpointsAndQuantizationSteps() {
        let appearance = NSAppearance(named: .aqua)!
        for style: PinStyle in [.bars, .rings, .number] {
            func key(_ value: Int) -> PinIcon.Inputs {
                icon.inputs(state: .live, usage: reading(UInt16(value)), style: style, metrics: [.cpu], appearance: appearance)
            }
            #expect(key(0) != key(1))
            #expect(key(999) != key(1000))
            let thresholds = style == .bars
                ? (1...28).map { Int(ceil((Double($0) - 0.5) * 1000 / 28)) }
                : Array(stride(from: style == .number ? 5 : 10, through: 1000, by: 10))
            for threshold in thresholds {
                #expect(key(threshold - 1) != key(threshold))
            }
        }
    }

    @Test func labelHasNoNameWhenLocked() {
        let row = PinRow(connection: "id", name: "Private", address: "private.example", state: .live, reason: nil)
        let label = PinIcon.label(row: row, ordinal: 2, locked: true, usage: reading(), metrics: metrics)
        #expect(!label.contains(row.name) && !label.contains(row.address))
        #expect(label.contains("2") && label.contains("50%") && label.contains("100%") && label.contains("–"))
        let rounded = PinIcon.label(row: row, ordinal: 2, locked: true, usage: reading(345), metrics: [.cpu])
        #expect(rounded.contains("35%"))
    }
}
