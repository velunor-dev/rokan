// SwiftUI exposes accessibilityHint as AXHelp on macOS. Keep both the tracker and the drawn text out of AX.
// Attach the host lazily to the content view so sheets without a dropdown host share the same behavior. The content
// view of a sheet is a hosting view, which arranges its own layers and never draws a view added from outside, so there
// the host goes one level up.
// Dropdown placement uses top-left coordinates even when the window's AppKit content is unflipped.
// Text.LayoutKey can omit a line too narrow for even the ellipsis. Compare single-line widths
// through a zero- or one-point geometry observer. For wrapping text compare heights at the same width.
// Delay, warm-up and fade come from the motion tokens and the shadow and edge from the tooltip elevation. The host is
// AppKit and sees no SwiftUI environment, so dropdownHost() hands each window's host its Motion through TooltipMotion;
// a window without one shows tooltips without the fade. Only a hidden tooltip fades in: new text for a visible one
// redraws it in place, and a fade still running stops when the window's motion turns off.
import AppKit
import RokanKit
import SwiftUI

enum TooltipVisibility {
    case always, truncated, multiline

    func shows(ideal: CGFloat, available: CGFloat) -> Bool {
        self == .always || ideal > available
    }
}

private struct TruncatedTooltip: ViewModifier {
    let text: String
    let multiline: Bool
    @State private var clipped = false

    func body(content: Content) -> some View {
        if multiline {
            content.background {
                GeometryReader { visible in
                    let height = visible.size.height
                    Text(verbatim: text)
                        .lineLimit(nil)
                        .fixedSize(horizontal: false, vertical: true)
                        .hidden()
                        .onGeometryChange(for: Bool.self) { $0.size.height > height } action: { clipped = $0 }
                }
            }
            .tooltipContent(clipped ? text : "")
        } else {
            content.truncation($clipped).tooltipContent(clipped ? text : "")
        }
    }
}

private struct TooltipLayout: Layout {
    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews[0].sizeThatFits(proposal)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let label = subviews[0]
        label.place(at: bounds.origin, proposal: proposal)
        let ideal = label.sizeThatFits(.unspecified)
        let clipped = TooltipVisibility.truncated.shows(ideal: ideal.width, available: bounds.width)
        subviews[1].place(at: bounds.origin, proposal: ProposedViewSize(width: clipped ? 1 : 0, height: 1))
    }
}

extension View {
    @ViewBuilder func rokanTooltip(_ text: String, when visibility: TooltipVisibility = .always) -> some View {
        switch visibility {
        case .always: tooltipContent(text)
        case .truncated, .multiline: modifier(TruncatedTooltip(text: text, multiline: visibility == .multiline))
        }
    }

    func truncation(_ clipped: Binding<Bool>) -> some View {
        TooltipLayout {
            ZStack(alignment: .leading) { self }
            Color.clear
                .allowsHitTesting(false)
                .accessibilityHidden(true)
                .onGeometryChange(for: Bool.self) { $0.size.width > 0 } action: { clipped.wrappedValue = $0 }
        }
    }

    fileprivate func tooltipContent(_ text: String) -> some View {
        accessibilityHint(Text(verbatim: text))
            .overlay {
                if !text.isEmpty {
                    TooltipAnchor(text: text).allowsHitTesting(false).accessibilityHidden(true)
                }
            }
    }
}

extension EnvironmentValues {
    @Entry var tooltipDelay: TimeInterval?
}

private struct TooltipAnchor: NSViewRepresentable {
    @Environment(\.tooltipDelay) private var delay
    let text: String
    @Environment(SettingsStore.self) private var settings

    func makeNSView(context: Context) -> TooltipTarget { TooltipTarget() }
    func updateNSView(_ view: TooltipTarget, context: Context) {
        view.delay = delay
        view.configure(text, theme: settings.theme)
    }
}

extension NSView {
    func setRokanTooltip(_ text: String?, theme: Theme, when visibility: TooltipVisibility = .always) {
        let target = subviews.first { $0 is TooltipTarget } as? TooltipTarget
        guard let text, !text.isEmpty, visibility.shows(ideal: intrinsicContentSize.width, available: bounds.width) else {
            guard target != nil else { return }
            setAccessibilityHelp(nil)
            target?.removeFromSuperview()
            return
        }
        setAccessibilityHelp(text)
        let tracker = target ?? TooltipTarget(frame: bounds)
        tracker.configure(text, theme: theme)
        if target == nil {
            tracker.autoresizingMask = [.width, .height]
            addSubview(tracker)
        }
    }
}

private protocol HostingRoot: NSView {}
extension NSHostingView: HostingRoot {}

extension NSWindow {
    var tooltipRoot: NSView? { contentView is any HostingRoot ? contentView?.superview : contentView }
}

final class TooltipTarget: NSView {
    var delay: TimeInterval?
    private(set) var text = ""
    private(set) var theme: Theme?
    private(set) weak var host: TooltipHost?

    override init(frame: NSRect) {
        super.init(frame: frame)
        setAccessibilityElement(false)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.activeInKeyWindow, .inVisibleRect, .mouseEnteredAndExited, .mouseMoved], owner: self))
    }

    required init?(coder: NSCoder) { nil }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    func configure(_ text: String, theme: Theme) {
        guard self.text != text || self.theme != theme else { return }
        self.text = text
        self.theme = theme
        if host?.target === self, host?.isHidden == false { host?.show() }
    }

    override func mouseEntered(with event: NSEvent) {
        guard let root = window?.tooltipRoot else { return }
        let host = TooltipHost.attached(to: root)
        self.host = host
        host.enter(self, x: root.convert(event.locationInWindow, from: nil).x)
    }

    override func mouseMoved(with event: NSEvent) {
        if let host, host.target === self, host.isHidden, let root = host.superview {
            host.x = root.convert(event.locationInWindow, from: nil).x
        }
    }

    override func mouseExited(with event: NSEvent) { leave() }
    override func viewWillMove(toWindow newWindow: NSWindow?) {
        leave()
        super.viewWillMove(toWindow: newWindow)
    }

    private func leave() {
        if host?.target === self { host?.dismiss() }
        host = nil
    }
}

struct TooltipMotion: NSViewRepresentable {
    @ControlMotion private var motion

    func makeNSView(context: Context) -> TooltipMotionView { TooltipMotionView() }
    func updateNSView(_ view: TooltipMotionView, context: Context) { view.motion = motion }
}

final class TooltipMotionView: NSView {
    var motion: Motion? {
        didSet { publish() }
    }

    override func hitTest(_ point: NSPoint) -> NSView? { nil }
    override func isAccessibilityElement() -> Bool { false }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        publish()
    }

    private func publish() {
        guard let root = window?.tooltipRoot else { return }
        TooltipHost.attached(to: root).motion = motion
    }
}

final class TooltipHost: NSView {
    static func inView(_ root: NSView) -> TooltipHost? {
        root.subviews.first { $0 is TooltipHost } as? TooltipHost
    }

    static func attached(to root: NSView) -> TooltipHost {
        if let host = inView(root) { return host }
        let host = TooltipHost(frame: .zero)
        root.addSubview(host)
        return host
    }

    var motion: Motion? {
        didSet { if motion?.enabled != true { layer?.removeAnimation(forKey: "fade") } }
    }

    private(set) weak var target: TooltipTarget?
    private weak var previous: TooltipTarget?
    private var hiddenAt: ContinuousClock.Instant?
    private(set) var pending: Timer?
    private var monitor: Any?
    private var label = NSAttributedString()
    var x: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        isHidden = true
        setAccessibilityElement(false)
        wantsLayer = true
    }

    required init?(coder: NSCoder) { nil }
    override var isFlipped: Bool { true }
    override func hitTest(_ point: NSPoint) -> NSView? { nil }

    override func viewWillMove(toWindow newWindow: NSWindow?) {
        dismiss()
        NotificationCenter.default.removeObserver(self)
        if let newWindow {
            NotificationCenter.default.addObserver(self, selector: #selector(dismiss), name: NSWindow.didResignKeyNotification, object: newWindow)
        }
        super.viewWillMove(toWindow: newWindow)
    }

    func enter(_ target: TooltipTarget, x: CGFloat) {
        dismiss()
        self.target = target
        self.x = x
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown, .scrollWheel, .keyDown]) { [weak self] event in
            if event.window === self?.window { self?.dismiss() }
            return event
        }
        let tokens = target.theme?.motion
        if let hiddenAt, let tokens, previous !== target, hiddenAt.duration(to: .now) < .seconds(tokens.tooltipWarmup) {
            show()
        } else {
            pending = Timer.scheduledTimer(timeInterval: target.delay ?? tokens?.tooltipDelay ?? 0.3, target: self, selector: #selector(show),
                                           userInfo: nil, repeats: false)
        }
    }

    @objc func dismiss() {
        pending?.invalidate()
        pending = nil
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        if !isHidden {
            previous = target
            hiddenAt = .now
            isHidden = true
            label = NSAttributedString()
        }
        target = nil
    }

    @objc func show() {
        pending = nil
        guard let root = superview, let target, let theme = target.theme, !target.isHiddenOrHasHiddenAncestor else { return dismiss() }
        let inset = theme.spacing(1)
        let pad = theme.spacing(0)
        let radius = CGFloat(theme.metrics.radius)
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = theme.spacing(3)
        paragraph.maximumLineHeight = theme.spacing(3)
        label = NSAttributedString(string: target.text, attributes: [
            .font: theme.font(.small), .foregroundColor: theme.nsColor(.text), .paragraphStyle: paragraph,
        ])
        let width = min(root.bounds.width, CGFloat(theme.metrics.detailMax)) - 2 * inset
        let fit = label.boundingRect(with: CGSize(width: width, height: .greatestFiniteMagnitude), options: .usesLineFragmentOrigin)
        let size = CGSize(width: ceil(fit.width) + 2 * inset, height: ceil(fit.height) + 2 * pad)
        var anchor = target.convert(target.bounds, to: root)
        anchor.origin.x = x
        if !root.isFlipped { anchor.origin.y = root.bounds.height - anchor.maxY }
        var rect = Dropdown.listFrame(button: anchor, size: size, gap: radius, bounds: root.bounds.size)
        if !root.isFlipped { rect.origin.y = root.bounds.height - rect.maxY }
        frame = rect
        let elevation = theme.elevation.tooltip
        let unit = CGFloat(theme.metrics.scale)
        layer?.backgroundColor = theme.nsColor(.panelRaised).cgColor
        layer?.cornerRadius = radius
        layer?.borderColor = theme.nsColor(.separator).withAlphaComponent(elevation.edge).cgColor
        layer?.borderWidth = CGFloat(theme.metrics.separator) / (window?.backingScaleFactor ?? 2)
        layer?.shadowColor = theme.nsColor(.terminal).cgColor
        layer?.shadowOpacity = Float(elevation.contact.opacity)
        layer?.shadowRadius = CGFloat(elevation.contact.blur) * unit
        layer?.shadowOffset = CGSize(width: 0, height: CGFloat(elevation.contact.y) * unit)
        needsDisplay = true
        guard isHidden else { return }
        isHidden = false
        if let fade = motion?.basic("opacity") {
            fade.fromValue = 0
            fade.toValue = 1
            fade.duration = theme.motion.tooltipFade
            fade.timingFunction = theme.motion.enter.timingFunction
            layer?.add(fade, forKey: "fade")
        }
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme = target?.theme else { return }
        label.draw(with: bounds.insetBy(dx: theme.spacing(1), dy: theme.spacing(0)), options: .usesLineFragmentOrigin)
    }
}

#if canImport(RokanMock)
@MainActor public enum TooltipShot {
    public static func setNote(_ note: String, on cell: NSView, theme: Theme) {
        cell.setRokanTooltip(note, theme: theme)
    }

    public static func show(_ view: NSView, at point: NSPoint, text: String) -> Bool {
        guard let target = view as? TooltipTarget, let root = target.window?.tooltipRoot,
              target.text == text, !target.isHiddenOrHasHiddenAncestor,
              target.bounds.intersection(target.visibleRect).contains(target.convert(point, from: nil)) else { return false }
        let host = TooltipHost.attached(to: root)
        host.enter(target, x: root.convert(point, from: nil).x)
        host.pending?.fire()
        return !host.isHidden
    }

    public static func visible(in window: NSWindow) -> NSView? {
        window.tooltipRoot.flatMap(TooltipHost.inView).flatMap { $0.isHidden ? nil : $0 }
    }
}
#endif
