import AppKit
import RokanViews
import Testing

@MainActor final class TestStatusHost: StatusHost {
    let window: NSWindow
    var clicked: (() -> Void)?
    var appearance = NSAppearance(named: .aqua)! {
        didSet { onAppearanceChange?() }
    }
    var onAppearanceChange: (() -> Void)?
    var onDismiss: (() -> Void)?
    var removed = false
    var title: String?
    var toolTip: String?
    var length: CGFloat = NSStatusItem.squareLength
    var image: NSImage?
    var labels: [String] = []
    var isPresented: Bool { window.contentView != nil }
    var isVisible = true

    init() {
        AX.enable(true)
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 640),
                          styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = nil
    }

    func show(image: NSImage, label: String, title: String?, toolTip: String?, length: CGFloat) {
        self.title = title
        self.toolTip = toolTip
        self.length = length
        self.image = image
        labels.append(label)
    }

    func present(_ content: NSView) {
        window.contentView = content
        content.layoutSubtreeIfNeeded()
    }

    func dismiss() {
        guard isPresented else { return }
        window.contentView = nil
        onDismiss?()
    }

    func remove() {
        dismiss()
        clicked = nil
        removed = true
    }

    var cornerAlpha: CGFloat? {
        guard let content = window.contentView else { return nil }
        window.setContentSize(content.intrinsicContentSize)
        content.layoutSubtreeIfNeeded()
        guard let image = content.bitmapImageRepForCachingDisplay(in: content.bounds) else { return nil }
        content.cacheDisplay(in: content.bounds, to: image)
        return image.colorAt(x: 0, y: 0)?.alphaComponent
    }

    func close() {
        dismiss()
        window.close()
        AX.enable(false)
    }

    func element(_ id: String) -> NSObject? {
        window.contentView?.layoutSubtreeIfNeeded()
        return AX.find(id, in: window)
    }

    func press(_ id: String) throws { AX.press(try #require(element(id))) }

    var texts: [String] {
        window.contentView?.layoutSubtreeIfNeeded()
        return AX.all(in: window).flatMap { [AX.name($0), AX.value($0)] }
    }
}
