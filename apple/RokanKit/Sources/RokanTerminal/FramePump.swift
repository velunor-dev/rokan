// Per-view display link. A nil draw result means the terminal is gone, while an idle view can wake again.
// Keep a slow link for a blinking cursor so idle throttling preserves its period without full-rate drawing.
import AppKit
import QuartzCore
import RokanKit

@MainActor final class FramePump: NSObject {
    private static let blinkRate = CAFrameRateRange(minimum: 4, maximum: 10, preferred: 10)

    var now: () -> TimeInterval = CACurrentMediaTime
    var motion = MotionPolicy.hidden {
        didSet { updateRate(); update() }
    }
    var visible: Bool { motion != .hidden }
    private var lastStep: TimeInterval = 0
    var blinking = false
    private(set) var active = false
    private var slow = false
    private var last: TimeInterval = 0
    private var link: CADisplayLink?
    private let draw: (TimeInterval) -> Bool?

    init(view: NSView, draw: @escaping (TimeInterval) -> Bool?) {
        self.draw = draw
        super.init()
        let link = view.displayLink(target: self, selector: #selector(step(_:)))
        link.add(to: .main, forMode: .common)
        self.link = link
        resume()
    }

    var isPaused: Bool {
        link?.isPaused ?? true
    }

    var frameRate: CAFrameRateRange {
        link?.preferredFrameRateRange ?? .default
    }

    func tick(now: TimeInterval) {
        guard let drew = draw(now) else {
            active = false
            return update()
        }
        if drew { last = now }
        let idle = now - last >= 1
        if idle, !blinking { active = false }
        setSlow(idle)
        update()
    }

    func resume() {
        last = now()
        active = true
        setSlow(false)
        update()
    }

    func invalidate() {
        link?.invalidate()
        link = nil
        active = false
    }

    @objc private func step(_ link: CADisplayLink) {
        let time = now()
        guard visible, motion != .unfocused || time - lastStep >= MotionPolicy.interval else { return }
        lastStep = time
        tick(now: time)
    }

    private func setSlow(_ slow: Bool) {
        guard slow != self.slow else { return }
        self.slow = slow
        updateRate()
    }

    private func updateRate() {
        link?.preferredFrameRateRange = slow && motion == .focused ? Self.blinkRate : motion.range
    }

    private func update() {
        link?.isPaused = !(active && visible)
    }
}
