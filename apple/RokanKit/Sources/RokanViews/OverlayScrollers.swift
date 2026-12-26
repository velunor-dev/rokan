// Overlay scrollers keep content width independent of system preferences. In SwiftUI attach the probe to the
// scrolling content so only its nearest enclosing scroll view changes. Reapply on the next run-loop pass because
// AppKit resets style from the same notification and observer order is undefined. SwiftUI also resets it, when the
// content first outgrows the view, so the style is watched. Customize only knob drawing to preserve native tracking
// and fades.
//
// EdgeFade is only for sidebars, details and menus: it covers the edge that has more content beyond it, takes no
// clicks and has no motion of its own. It draws with NSGradient, not a gradient layer, so cacheDisplay captures it.
// While the focus is inside the scrolled content no edge fades, so it never covers a focus ring; rows and buttons take
// focus only from the keyboard. SwiftUI keeps its hosting view as first responder, so its content reports the focus
// through a FocusState, and AppKit content through the window's first responder, except a selectable text, which a click
// makes first responder. A menu holds the focus outside its scrolled content and brings its row clear of the fade instead.
import AppKit
import RokanKit
import SwiftUI

final class OverlayScrollView: NSScrollView {
    override init(frame: NSRect) {
        super.init(frame: frame)
        scrollerStyle = .overlay
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var scrollerStyle: NSScroller.Style {
        get { super.scrollerStyle }
        set { super.scrollerStyle = .overlay }
    }
}

private final class OverlayScroller: NSScroller {
    override class var isCompatibleWithOverlayScrollers: Bool { true }
    var theme: Theme?

    override func drawKnob() {
        guard let theme else { return }
        let width = CGFloat(theme.metrics.radius)
        let inset = CGFloat(theme.metrics.accentLine)
        var knob = rect(for: .knob)
        if bounds.height > bounds.width {
            knob.origin.x = bounds.maxX - width - inset
            knob.size.width = width
        } else {
            knob.origin.y = isFlipped ? bounds.maxY - width - inset : inset
            knob.size.height = width
        }
        theme.nsColor(.track).withAlphaComponent(0.18).setFill()
        NSBezierPath(roundedRect: knob, xRadius: width / 2, yRadius: width / 2).fill()
    }

    override func drawKnobSlot(in slotRect: NSRect, highlight flag: Bool) {}
}

extension NSScrollView {
    func styleOverlayScrollers(_ theme: Theme, fade surface: ThemeColorName? = nil, focused: Bool = false) {
        if scrollerStyle != .overlay { scrollerStyle = .overlay }
        for key in [\NSScrollView.verticalScroller, \.horizontalScroller] {
            guard let current = self[keyPath: key] else { continue }
            let scroller = current as? OverlayScroller ?? OverlayScroller(frame: current.frame)
            if scroller.theme != theme {
                scroller.theme = theme
                scroller.needsDisplay = true
            }
            if scroller !== current { self[keyPath: key] = scroller }
        }
        guard let surface else { return }
        let fade = subviews.lazy.compactMap { $0 as? EdgeFade }.first ?? EdgeFade(in: self)
        fade.style(theme.nsColor(surface), height: CGFloat(theme.metrics.edgeFade), focused: focused)
    }
}

final class EdgeFade: NSView {
    private(set) var top = false
    private(set) var bottom = false
    private var color = NSColor.clear
    private var height: CGFloat = 0
    private var focused = false
    private var responder: NSKeyValueObservation?

    override var isFlipped: Bool { true }

    init(in scroll: NSScrollView) {
        let clip = scroll.contentView
        super.init(frame: clip.frame)
        autoresizingMask = [.width, .height]
        scroll.addSubview(self, positioned: .above, relativeTo: clip)
        clip.postsBoundsChangedNotifications = true
        for (name, view) in [(NSView.boundsDidChangeNotification, clip), (NSView.frameDidChangeNotification, clip),
                             (NSView.frameDidChangeNotification, scroll.documentView)] {
            NotificationCenter.default.addObserver(self, selector: #selector(refresh), name: name, object: view)
        }
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        nil
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        responder = window?.observe(\.firstResponder) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.refresh() }
        }
        refresh()
    }

    func style(_ color: NSColor, height: CGFloat, focused: Bool) {
        self.focused = focused
        if color != self.color || height != self.height {
            self.color = color
            self.height = height
            needsDisplay = true
        }
        refresh()
    }

    @objc private func refresh() {
        guard let scroll = superview as? NSScrollView, let document = scroll.documentView else { return }
        let visible = scroll.documentVisibleRect
        let responder = window?.firstResponder as? NSView
        let selectable = (responder as? NSText)?.isFieldEditor == false
        let focused = focused || !selectable && responder?.isDescendant(of: document) == true
        let sides = focused ? (false, false) : (visible.minY - document.bounds.minY >= 1, document.bounds.maxY - visible.maxY >= 1)
        guard sides != (top, bottom) else { return }
        (top, bottom) = sides
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let gradient = NSGradient(starting: color, ending: color.withAlphaComponent(0)) else { return }
        let height = min(height, bounds.height / 2)
        if top { gradient.draw(in: NSRect(x: 0, y: 0, width: bounds.width, height: height), angle: 90) }
        if bottom { gradient.draw(in: NSRect(x: 0, y: bounds.maxY - height, width: bounds.width, height: height), angle: -90) }
    }
}

extension View {
    func overlayScrollers() -> some View {
        background(OverlayScrollers())
    }

    func overlayScrollers(fade: ThemeColorName) -> some View {
        modifier(FadedScrollers(fade: fade))
    }
}

private struct FadedScrollers: ViewModifier {
    let fade: ThemeColorName
    @FocusState private var focused: Bool

    func body(content: Content) -> some View {
        content.focused($focused).background(OverlayScrollers(fade: fade, focused: focused))
    }
}

private struct OverlayScrollers: NSViewRepresentable {
    var fade: ThemeColorName?
    var focused = false
    @Environment(SettingsStore.self) private var settings

    func makeNSView(context: Context) -> Probe {
        Probe()
    }

    func updateNSView(_ view: Probe, context: Context) {
        view.theme = settings.theme
        view.fade = fade
        view.focused = focused
        view.apply()
    }

    final class Probe: NSView {
        var theme: Theme?
        var fade: ThemeColorName?
        var focused = false
        private var style: NSKeyValueObservation?

        override init(frame: NSRect) {
            super.init(frame: frame)
            setAccessibilityElement(false)
            NotificationCenter.default.addObserver(
                self, selector: #selector(styleChanged), name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil
            )
        }

        required init?(coder: NSCoder) {
            nil
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            apply()
            style = enclosingScrollView?.observe(\.scrollerStyle) { [weak self] scroll, _ in
                MainActor.assumeIsolated { if scroll.scrollerStyle != .overlay { self?.apply() } }
            }
        }

        override func hitTest(_ point: NSPoint) -> NSView? {
            nil
        }

        @objc private func styleChanged() {
            RunLoop.main.perform { [weak self] in
                MainActor.assumeIsolated { self?.apply() }
            }
        }

        func apply() {
            if let theme { enclosingScrollView?.styleOverlayScrollers(theme, fade: fade, focused: focused) }
        }
    }
}
