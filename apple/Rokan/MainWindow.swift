// AppKit owns main-window sizing, visibility and title bar layout. Restore saved geometry before enforcing
// the theme minimum capped to the screen. A plain container stops NSHostingView from resetting size limits even
// with sizing options disabled. Resize the title bar container outside full screen because an accessory would
// intercept clicks intended for SwiftUI. AppKit disables Close while a document-modal sheet is attached.
// Treat sharingType as an extra precaution. The lock page must replace the shell. SwiftUI can miss initial
// focus if the window locks while inactive. When it becomes key, focus a lone secure field without disturbing
// active text editors or the two-field reset form.
import AppKit
import RokanCore
import RokanKit
import RokanViews
import SwiftUI

final class MainWindowController: NSWindowController, NSWindowDelegate {
    private let model: AppModel
    let state = WindowState()
    var canClose: @MainActor () -> Bool = { true }
    var onClose: @MainActor () -> Void = {}

    static let designSize = NSSize(width: 1440, height: 900)
    private static let style: NSWindow.StyleMask = [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView]

    init(model: AppModel, content: some View, frameName: String?) {
        self.model = model
        let screen = NSScreen.main?.visibleFrame.size
        let minimum = Self.minContentSize(metrics: model.settings.theme.metrics, screen: screen)
        let scale = CGFloat(model.settings.theme.metrics.scale)
        let window = NSWindow(
            contentRect: NSRect(origin: .zero, size: Self.defaultContentSize(scale: scale, minimum: minimum, screen: screen)),
            styleMask: Self.style,
            backing: .buffered,
            defer: false
        )
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.isReleasedWhenClosed = false
        window.autorecalculatesKeyViewLoop = true
        state.watchMotion(of: window)
        let hosting = NSHostingView(rootView: content.focusRings().environment(model.settings).environment(state))
        hosting.sizingOptions = []
        hosting.safeAreaRegions = []
        hosting.autoresizingMask = [.width, .height]
        let container = NSView()
        window.contentView = container
        hosting.frame = container.bounds
        container.addSubview(hosting)
        super.init(window: window)
        window.delegate = self
        if !(frameName.map(window.setFrameUsingName) ?? false) { window.center() }
        if let frameName { window.setFrameAutosaveName(frameName) }
        observe()
    }

    required init?(coder: NSCoder) {
        nil
    }

    static func minContentSize(metrics: Metrics, screen: NSSize?) -> NSSize {
        let size = NSSize(width: CGFloat(metrics.minWindowWidth), height: CGFloat(metrics.minWindowHeight))
        guard let screen else { return size }
        return NSSize(width: min(size.width, screen.width), height: min(size.height, screen.height))
    }

    static func defaultContentSize(scale: CGFloat, minimum: NSSize, screen: NSSize?) -> NSSize {
        let size = NSSize(width: (designSize.width * scale).rounded(), height: (designSize.height * scale).rounded())
        guard let screen else { return size }
        let fitted = NSWindow.contentRect(forFrameRect: NSRect(origin: .zero, size: screen), styleMask: style).size
        return NSSize(
            width: max(min(size.width, fitted.width), minimum.width), height: max(min(size.height, fitted.height), minimum.height)
        )
    }

    func windowShouldClose(_ sender: NSWindow) -> Bool {
        canClose()
    }

    func windowWillClose(_ notification: Notification) {
        onClose()
    }

    func windowDidBecomeKey(_ notification: Notification) {
        guard model.lock.locked, let window, !(window.firstResponder is NSText) else { return }
        window.contentView?.layoutSubtreeIfNeeded()
        var (stack, fields) = ([window.contentView].compactMap { $0 }, [NSSecureTextField]())
        while let view = stack.popLast() {
            if let field = view as? NSSecureTextField { fields.append(field) }
            stack += view.subviews
        }
        if fields.count == 1 { window.makeFirstResponder(fields[0]) }
    }

    func windowDidChangeScreen(_ notification: Notification) {
        update()
    }

    func windowDidChangeOcclusionState(_ notification: Notification) {
        update()
    }

    func windowDidUpdate(_ notification: Notification) {
        layoutButtons()
    }

    func windowDidResize(_ notification: Notification) {
        layoutButtons()
    }

    private func layoutButtons() {
        guard let window, let close = window.standardWindowButton(.closeButton),
              let minimize = window.standardWindowButton(.miniaturizeButton), let zoom = window.standardWindowButton(.zoomButton),
              let bar = close.superview, let container = bar.superview else { return }
        let theme = model.settings.theme
        let height = CGFloat(theme.metrics.h44)
        if !window.styleMask.contains(.fullScreen) {
            let frame = NSRect(x: container.frame.minX, y: window.frame.height - height, width: container.frame.width, height: height)
            if container.frame != frame { container.frame = frame }
            if bar.frame != container.bounds { bar.frame = container.bounds }
        }
        let target = bar.convert(NSPoint(x: theme.spacing(4), y: container.frame.midY), from: container.superview)
        let dx = target.x - close.frame.minX
        for button in [close, minimize, zoom] {
            let frame = button.frame
            let origin = NSPoint(x: frame.minX + dx, y: target.y - frame.height / 2)
            if origin != frame.origin { button.setFrameOrigin(origin) }
        }
        let inset = zoom.convert(zoom.bounds, to: nil).maxX + theme.spacing(3)
        if state.leadingInset != inset { state.leadingInset = inset }
    }

    private func observe() {
        withObservationTracking {
            update()
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
    }

    private func update() {
        guard let window else { return }
        let theme = model.settings.theme
        window.backgroundColor = theme.nsColor(.background)
        let visible = window.screen?.visibleFrame
        let minimum = Self.minContentSize(metrics: theme.metrics, screen: visible?.size)
        window.contentMinSize = minimum
        let content = window.contentRect(forFrameRect: window.frame)
        if content.width < minimum.width || content.height < minimum.height {
            let width = max(content.width, minimum.width)
            let height = max(content.height, minimum.height)
            var frame = window.frameRect(forContentRect: NSRect(x: content.minX, y: content.maxY - height, width: width, height: height))
            if let visible {
                frame.size.width = min(frame.width, visible.width)
                frame.size.height = min(frame.height, visible.height)
                frame.origin.x = min(max(frame.minX, visible.minX), visible.maxX - frame.width)
                frame.origin.y = min(max(frame.minY, visible.minY), visible.maxY - frame.height)
            }
            window.setFrame(frame, display: true)
        }
        layoutButtons()
        window.sharingType = model.lock.locked ? .none : .readOnly
    }
}
