// Shared pane and dock splitter. Axis describes movement, perpendicular to the separator. Drag updates are
// previews until release, whereas keyboard and accessibility steps commit immediately. Preserve existing focus
// during mouse drags and follow system keyboard navigation for Tab access.
//
// The hover line lies over the separator, at the middle of the hit area. It stays for the whole drag, even while the
// pointer is outside the hit area.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct SplitHandle: NSViewRepresentable {
    let id: String
    let axis: RokanCore.Axis
    let ratio: Float
    let length: CGFloat
    var range: ClosedRange<Float> = SplitterView.range
    var step: Float = SplitterView.step
    var reset: (@MainActor () -> Void)?
    let change: @MainActor (Float, Bool) -> Void
    @Environment(SettingsStore.self) private var settings

    func makeNSView(context: Context) -> SplitterView {
        SplitterView()
    }

    func updateNSView(_ view: SplitterView, context: Context) {
        view.setAccessibilityIdentifier(id)
        view.axis = axis
        view.ratio = ratio
        view.length = length
        view.range = range
        view.step = step
        view.reset = reset
        view.change = change
        view.theme = settings.theme
    }
}

final class SplitterView: NSView {
    static let range: ClosedRange<Float> = 0.1...0.9
    static let step: Float = 0.05

    var axis = RokanCore.Axis.horizontal
    var ratio: Float = 0.5
    var length: CGFloat = 0
    var range = SplitterView.range
    var step = SplitterView.step
    var reset: (@MainActor () -> Void)?
    var change: @MainActor (Float, Bool) -> Void = { _, _ in }
    var theme: Theme? { didSet { if theme != oldValue { needsDisplay = true } } }
    private var start: (point: NSPoint, ratio: Float)? { didSet { needsDisplay = true } }
    private var hovered = false { didSet { needsDisplay = true } }

    override init(frame: NSRect) {
        super.init(frame: frame)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.inVisibleRect, .activeInKeyWindow, .mouseEnteredAndExited], owner: self))
    }

    required init?(coder: NSCoder) { nil }

    var line: NSRect? {
        guard let theme, hovered || start != nil else { return nil }
        let thickness = CGFloat(theme.metrics.accentLine)
        return axis == .horizontal
            ? NSRect(x: bounds.midX - thickness / 2, y: 0, width: thickness, height: bounds.height)
            : NSRect(x: 0, y: bounds.midY - thickness / 2, width: bounds.width, height: thickness)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let line, let theme else { return }
        theme.nsColor(.statusInfo).setFill()
        line.fill()
    }

    override func mouseEntered(with event: NSEvent) { hovered = true }
    override func mouseExited(with event: NSEvent) { hovered = false }

    override func resetCursorRects() {
        addCursorRect(bounds, cursor: axis == .horizontal ? .resizeLeftRight : .resizeUpDown)
    }

    override func mouseDown(with event: NSEvent) {
        if event.clickCount == 2, let reset {
            reset()
            return
        }
        start = (event.locationInWindow, ratio)
    }

    override func mouseDragged(with event: NSEvent) {
        guard let start else { return }
        change(dragged(from: start, to: event.locationInWindow), false)
    }

    override func mouseUp(with event: NSEvent) {
        guard let start else { return }
        self.start = nil
        hovered = bounds.contains(convert(event.locationInWindow, from: nil))
        change(dragged(from: start, to: event.locationInWindow), true)
    }

    private func dragged(from start: (point: NSPoint, ratio: Float), to point: NSPoint) -> Float {
        guard length > 0 else { return start.ratio }
        let delta = axis == .horizontal ? point.x - start.point.x : start.point.y - point.y
        return clamped(start.ratio + Float(delta / length))
    }

    private func clamped(_ value: Float) -> Float {
        min(max(value, range.lowerBound), range.upperBound)
    }

    private func move(by delta: Float) {
        change(clamped(ratio + delta), true)
    }

    override var acceptsFirstResponder: Bool {
        NSApp?.currentEvent?.type != .leftMouseDown
    }

    override var canBecomeKeyView: Bool {
        NSApp.isFullKeyboardAccessEnabled && super.canBecomeKeyView
    }

    override func keyDown(with event: NSEvent) {
        switch (axis, event.specialKey) {
        case (.horizontal, .rightArrow?), (.vertical, .downArrow?): move(by: step)
        case (.horizontal, .leftArrow?), (.vertical, .upArrow?): move(by: -step)
        default: super.keyDown(with: event)
        }
    }

    override var focusRingMaskBounds: NSRect {
        showsFocusRing ? bounds : .zero
    }

    override func drawFocusRingMask() {
        if showsFocusRing { bounds.fill() }
    }

    override func isAccessibilityElement() -> Bool {
        true
    }

    override func accessibilityRole() -> NSAccessibility.Role? {
        .splitter
    }

    override func accessibilityLabel() -> String? {
        L("ui-splitter")
    }

    override func accessibilityValue() -> Any? {
        ratio
    }

    override func accessibilityPerformIncrement() -> Bool {
        move(by: step)
        return true
    }

    override func accessibilityPerformDecrement() -> Bool {
        move(by: -step)
        return true
    }
}
