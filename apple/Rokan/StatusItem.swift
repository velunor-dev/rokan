// Mouse-down on the status button belongs to its action even if the outside monitor or
// resign-key notification arrives first. Only a dispatch that began over the button of an
// already-open panel is exempt. AppKit can keep the opening event as current after dispatch.
// AppKit briefly changes the button appearance for menu bar replicant snapshots. Only changes lasting until the next main queue turn count.
// AppKit setters can recalculate the item length and schedule replicant updates even for equal values, so show writes only changed values.
import AppKit
import RokanViews

func panelFrame(anchor: NSRect, screen: NSRect, content: NSSize) -> NSRect {
    let inset: CGFloat = 8
    let x = max(screen.minX + inset, min(anchor.minX, screen.maxX - content.width - inset))
    let top = anchor.minY - inset
    let height = min(content.height, max(0, top - screen.minY - inset))
    return NSRect(x: x, y: top - height, width: content.width, height: height)
}

@objc(RokanApplication) final class RokanApplication: NSApplication {
    weak var openPanelButton: NSButton?
    private(set) var dispatchingStatusButtonDown = false

    override func sendEvent(_ event: NSEvent) {
        let outerDispatch = dispatchingStatusButtonDown
        dispatchingStatusButtonDown = isOpenPanelButtonDown(event)
        defer { dispatchingStatusButtonDown = outerDispatch }
        super.sendEvent(event)
    }

    func clearExemption(for button: NSButton?) {
        if openPanelButton === button { openPanelButton = nil }
    }

    private func isOpenPanelButtonDown(_ event: NSEvent) -> Bool {
        guard event.type == .leftMouseDown || event.type == .rightMouseDown,
              let button = openPanelButton, let window = button.window, event.window === window,
              let content = window.contentView else { return false }
        let point = content.superview?.convert(event.locationInWindow, from: nil) ?? event.locationInWindow
        return content.hitTest(point)?.isDescendant(of: button) == true
    }
}

private final class TrayWindow: NSPanel {
    var onCancel: (() -> Void)?

    init() {
        super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        level = .popUpMenu
        appearance = NSAppearance(named: .darkAqua)
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary]
        hidesOnDeactivate = false
        isReleasedWhenClosed = false
    }

    override var canBecomeKey: Bool { !ignoresMouseEvents }

    override func sendEvent(_ event: NSEvent) {
        if !ignoresMouseEvents { super.sendEvent(event) }
    }

    override func cancelOperation(_ sender: Any?) { onCancel?() }
}

@MainActor final class StatusItem: NSObject, StatusHost, NSWindowDelegate {
    private let application = NSApp as! RokanApplication
    private let item: NSStatusItem?
    private let button: NSButton?
    var onDismiss: (() -> Void)?
    var onAppearanceChange: (() -> Void)?
    var appearance: NSAppearance { button?.effectiveAppearance ?? application.effectiveAppearance }
    private var appearanceObservation: NSKeyValueObservation?
    private var appearanceName: NSAppearance.Name?
    private var appearanceCheckScheduled = false
    private var panel: TrayWindow?
    private var monitors: [Any] = []
    var clicked: (() -> Void)?
    var isPresented: Bool { panel != nil }
    var isVisible: Bool {
        get { item?.isVisible ?? false }
        set { if let item, item.isVisible != newValue { item.isVisible = newValue } }
    }

    override convenience init() {
        let item = NSStatusBar.system.statusItem(withLength: NSStatusItem.squareLength)
        self.init(item: item, button: item.button)
    }

    init(item: NSStatusItem?, button: NSButton?) {
        self.item = item
        self.button = button
        appearanceName = button?.effectiveAppearance.name
        super.init()
        button?.target = self
        button?.action = #selector(click)
        button?.sendAction(on: [.leftMouseDown, .rightMouseDown])
        appearanceObservation = button?.observe(\.effectiveAppearance) { [weak self] _, _ in
            MainActor.assumeIsolated { self?.scheduleAppearanceCheck() }
        }
    }

    private func scheduleAppearanceCheck() {
        guard !appearanceCheckScheduled else { return }
        appearanceCheckScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            appearanceCheckScheduled = false
            let name = appearance.name
            guard name != appearanceName else { return }
            appearanceName = name
            onAppearanceChange?()
        }
    }

    @objc private func click() {
        switch NSApp.currentEvent?.type {
        case .leftMouseUp, .rightMouseUp: return
        default: clicked?()
        }
    }

    func show(image: NSImage, label: String, title: String?, toolTip: String?, length: CGFloat) {
        if let item, item.length != length { item.length = length }
        guard let button else { return }
        let buttonTitle = title ?? ""
        if button.title != buttonTitle { button.title = buttonTitle }
        if title != nil {
            let font = NSFont.systemFont(ofSize: 11)
            if button.font != font { button.font = font }
        }
        let position: NSControl.ImagePosition = title == nil ? .imageOnly : .imageLeading
        if button.imagePosition != position { button.imagePosition = position }
        if button.toolTip != toolTip { button.toolTip = toolTip }
        if button.image !== image { button.image = image }
        if button.accessibilityLabel() != label { button.setAccessibilityLabel(label) }
    }

    private var anchor: NSRect? {
        guard let button, let window = button.window else { return nil }
        return window.convertToScreen(button.convert(button.bounds, to: nil))
    }

    private func onButton(_ event: NSEvent?) -> Bool {
        guard let event, event.type == .leftMouseDown || event.type == .rightMouseDown, let anchor else { return false }
        let point = event.window?.convertPoint(toScreen: event.locationInWindow) ?? event.cgEvent?.unflippedLocation ?? event.locationInWindow
        return anchor.contains(point)
    }

    func present(_ content: NSView) {
        guard panel == nil, let anchor, let screen = button?.window?.screen else { return }
        let panel = TrayWindow()
        self.panel = panel
        application.openPanelButton = button
        panel.onCancel = { [weak self] in self?.dismiss() }
        panel.delegate = self
        panel.setFrame(panelFrame(anchor: anchor, screen: screen.visibleFrame, content: content.intrinsicContentSize), display: false)
        if let container = panel.contentView {
            content.frame = container.bounds
            content.autoresizingMask = [.width, .height]
            container.addSubview(content)
        }
        panel.orderFrontRegardless()
        panel.makeKey()
        panel.recalculateKeyViewLoop()
        panel.makeFirstResponder(nil)
        panel.selectNextKeyView(nil)
        (content as? TrayHostingView)?.appear(at: anchor.midX - panel.frame.minX)
        button?.highlight(true)
        let downs: NSEvent.EventTypeMask = [.leftMouseDown, .rightMouseDown, .otherMouseDown]
        monitors = [
            NSEvent.addGlobalMonitorForEvents(matching: downs) { [weak self] event in
                guard let self, !self.onButton(event) else { return }
                self.dismiss()
            },
            NSEvent.addLocalMonitorForEvents(matching: downs) { [weak self] event in
                if let self, event.window !== self.panel, !self.application.dispatchingStatusButtonDown { self.dismiss() }
                return event
            }
        ].compactMap { $0 }
    }

    func windowDidUpdate(_ notification: Notification) {
        guard let panel, let content = panel.contentView?.subviews.first, let anchor, let screen = button?.window?.screen else { return }
        let frame = panelFrame(anchor: anchor, screen: screen.visibleFrame, content: content.intrinsicContentSize)
        if panel.frame != frame { panel.setFrame(frame, display: true) }
    }

    func windowDidResignKey(_ notification: Notification) {
        guard let panel, notification.object as? NSWindow === panel else { return }
        if application.openPanelButton === button && application.dispatchingStatusButtonDown { return }
        dismiss()
    }

    func dismiss() {
        guard let panel else { return }
        self.panel = nil
        application.clearExemption(for: button)
        monitors.forEach(NSEvent.removeMonitor)
        monitors.removeAll()
        panel.onCancel = nil
        panel.delegate = nil
        panel.ignoresMouseEvents = true
        panel.makeFirstResponder(nil)
        panel.resignKey()
        let finish: @MainActor () -> Void = {
            panel.orderOut(nil)
            panel.contentView = nil
        }
        if let content = panel.contentView?.subviews.first as? TrayHostingView, let anchor {
            content.setAccessibilityHidden(true)
            content.disappear(at: anchor.midX - panel.frame.minX, completion: finish)
        } else {
            finish()
        }
        button?.highlight(false)
        onDismiss?()
    }

    func remove() {
        dismiss()
        clicked = nil
        button?.target = nil
        button?.action = nil
        appearanceObservation?.invalidate()
        onAppearanceChange = nil
        onDismiss = nil
        if let item { NSStatusBar.system.removeStatusItem(item) }
    }
}
