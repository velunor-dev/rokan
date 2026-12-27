// Offscreen hosting, layout waits and teardown shared by package view tests.
// Commit pending animations before waiting for their completion. Other main-actor tests
// can occupy the run loop before AppKit gets its usual end-of-turn commit.
import AppKit
import SwiftUI
import Testing

@MainActor protocol HostedScene {
    associatedtype Hosting: NSView
    var fixture: Fixture { get }
    var hosting: Hosting { get }
}

extension HostedScene {
    func commitFrame() {
        hosting.layoutSubtreeIfNeeded()
        CATransaction.flush()
    }

    func until(at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool) async throws {
        try await fixture.waitUntil(laying: hosting, at: at, condition)
    }
}

@MainActor struct Pace {
    private var last: ContinuousClock.Instant?
    private(set) var stalled = false

    mutating func tick() {
        let now = ContinuousClock.now
        if let last, last.duration(to: now) > .milliseconds(80) { stalled = true }
        last = now
    }
}

@MainActor protocol HostedTable: HostedScene {
    associatedtype Row: Equatable
    var expectedRows: [Row] { get }
    func displayed() -> [Row]
}

extension HostedTable {
    func settled(at: SourceLocation = #_sourceLocation) async throws {
        try await until(at: at) { displayed() == expectedRows }
    }
}

extension Fixture {
    func waitUntil(
        laying view: @autoclosure () -> NSView?, at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool
    ) async throws {
        try await waitUntil(at: at) {
            view()?.layoutSubtreeIfNeeded()
            return condition()
        }
    }

    func close(_ window: NSWindow) {
        window.contentView = nil
        window.close()
        model.shutdown()
    }
}

extension NSView {
    func draws(_ color: NSColor) -> Bool {
        layoutSubtreeIfNeeded()
        let bitmap = bitmapImageRepForCachingDisplay(in: bounds)!
        cacheDisplay(in: bounds, to: bitmap)
        let target = color.usingColorSpace(bitmap.colorSpace)!
        let channels = [target.redComponent, target.greenComponent, target.blueComponent].map { Int(($0 * 255).rounded()) }
        let base = bitmap.bitmapData!
        let rowBytes = bitmap.bytesPerRow
        let step = bitmap.bitsPerPixel / 8
        let width = bitmap.pixelsWide
        let (red, green, blue) = (channels[0], channels[1], channels[2])
        for y in 0..<bitmap.pixelsHigh {
            var pixel = base + y * rowBytes
            for _ in 0..<width {
                if abs(Int(pixel[0]) - red) <= 3 && abs(Int(pixel[1]) - green) <= 3 && abs(Int(pixel[2]) - blue) <= 3 {
                    return true
                }
                pixel += step
            }
        }
        return false
    }
}

struct Observed<Content: View>: View {
    @ViewBuilder let content: () -> Content
    var body: some View { content() }
}

@MainActor @Observable final class Entry {
    var text = ""
    var chosen: Set<String> = []
    var commits = 0
    var closed = 0
    var binding: Binding<String> { Binding { self.text } set: { self.text = $0 } }

    init(_ text: String = "") { self.text = text }
}
