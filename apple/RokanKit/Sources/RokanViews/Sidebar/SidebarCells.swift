// Self-drawn AppKit sidebar cells. Cache symbols and shapes rendered by an offscreen NSHostingView at window
// scale because ImageRenderer antialiasing differs. Text matching assumes an opaque panel. Resume interrupted
// chevron animations from the presentation layer.
//
// Keep hit regions, focus rectangles and accessibility elements keyed by the same SidebarPart. Put identifiers on
// the elements themselves because NSTableView supplies its own accessible rows and ignores row-view identifiers.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

enum SidebarPart: Equatable {
    case main, chevron, add
    case chip(String)
}

struct SidebarTint: Equatable {
    let text: String
    let color: ThemeColorName
}

@MainActor enum SidebarDraw {
    private static var lineHeights: [NSFont: CGFloat] = [:]
    private static var pictures: [PictureKey: Picture] = [:]
    private static var fonts: [FontKey: NSFont] = [:]

    enum Shape: Hashable {
        case icon(Icon), filled, hollow, chip
    }

    private struct PictureKey: Hashable {
        let name: Shape
        let colors: [UInt32]
        let detail: Int
        let width: CGFloat
        let height: CGFloat
        let scale: CGFloat
    }

    private struct FontKey: Hashable {
        let size: CGFloat
        let weight: CGFloat
        let mono: Bool
        let family: String?
    }

    struct Picture {
        let image: CGImage
        let size: NSSize
    }

    static func font(_ size: CGFloat, weight: NSFont.Weight = .regular, mono: Bool = false, family: String? = nil) -> NSFont {
        let key = FontKey(size: size, weight: weight.rawValue, mono: mono, family: family)
        if let font = fonts[key] { return font }
        let font = mono ? NSFont.monospacedSystemFont(ofSize: size, weight: weight) : Theme.uiFont(family: family, size: size, weight: weight)
        fonts[key] = font
        return font
    }

    static func body(_ theme: Theme) -> NSFont {
        font(CGFloat(theme.metrics.body), family: theme.uiFamily)
    }

    static func small(_ theme: Theme) -> NSFont {
        font(CGFloat(theme.metrics.caption), family: theme.uiFamily)
    }

    static func lineHeight(_ font: NSFont) -> CGFloat {
        if let height = lineHeights[font] { return height }
        let height = NSAttributedString(string: "X", attributes: [.font: font]).size().height
        lineHeights[font] = height
        return height
    }

    static let paragraphs: [NSLineBreakMode: NSParagraphStyle] = Dictionary(
        uniqueKeysWithValues: [NSLineBreakMode.byTruncatingTail, .byTruncatingMiddle].map { mode in
            let paragraph = NSMutableParagraphStyle()
            paragraph.lineBreakMode = mode
            return (mode, paragraph)
        }
    )

    static func text(_ string: String, _ font: NSFont, _ color: NSColor, _ mode: NSLineBreakMode = .byTruncatingTail) -> NSAttributedString {
        NSAttributedString(string: string, attributes: [.font: font, .foregroundColor: color, .paragraphStyle: paragraphs[mode]!])
    }

    static func width(_ text: NSAttributedString, scale: CGFloat) -> CGFloat {
        ceil(text.size().width * scale) / scale
    }

    static func draw(_ text: NSAttributedString, x: CGFloat, y: CGFloat, width: CGFloat, font: NSFont) {
        guard width > 0 else { return }
        text.draw(with: NSRect(x: x, y: y, width: width, height: lineHeight(font)), options: [.usesLineFragmentOrigin, .truncatesLastVisibleLine])
    }

    static func image<Content: View>(
        _ name: Shape, _ colors: [NSColor], detail: Int = 0, size: NSSize, scale: CGFloat, @ViewBuilder _ content: () -> Content
    ) -> Picture? {
        let key = PictureKey(name: name, colors: colors.map(rgba), detail: detail, width: size.width, height: size.height, scale: scale)
        if let picture = pictures[key] { return picture }
        let canvas = NSSize(width: ceil(size.width), height: ceil(size.height))
        let view = AnyView(content().frame(width: size.width, height: size.height).frame(width: canvas.width, height: canvas.height, alignment: .topLeading))
        let image: CGImage?
        if scale == stage.backingScaleFactor, let hosting = stage.contentView as? NSHostingView<AnyView> {
            stage.setContentSize(canvas)
            hosting.rootView = view
            hosting.layoutSubtreeIfNeeded()
            image = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds).flatMap { rep in
                hosting.cacheDisplay(in: hosting.bounds, to: rep)
                return rep.cgImage
            }
        } else {
            let renderer = ImageRenderer(content: view)
            renderer.scale = scale
            image = renderer.cgImage
        }
        let picture = image.map { Picture(image: $0, size: canvas) }
        pictures[key] = picture
        return picture
    }

    private static let stage: NSWindow = {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 16, height: 16), styleMask: [.borderless], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let hosting = NSHostingView(rootView: AnyView(EmptyView()))
        hosting.sizingOptions = []
        window.contentView = hosting
        return window
    }()

    private static func rgba(_ color: NSColor) -> UInt32 {
        let rgb = color.usingColorSpace(.sRGB) ?? color
        return [rgb.redComponent, rgb.greenComponent, rgb.blueComponent, rgb.alphaComponent].reduce(0) { $0 << 8 | UInt32($1 * 255) }
    }

    static func symbol(_ name: Icon, color: NSColor, box: NSSize, scale: CGFloat) -> Picture? {
        image(.icon(name), [color], size: box, scale: scale) {
            Image(icon: name).resizable().scaledToFit().foregroundStyle(Color(nsColor: color))
        }
    }

    static func chevron(_ expanded: Bool, theme: Theme, box: NSSize, scale: CGFloat) -> Picture? {
        let icon: Icon = expanded ? .caretDown : .caretRight
        let size = chevronWidth(theme)
        return image(.icon(icon), [theme.nsColor(.textTertiary)], detail: Int(size), size: box, scale: scale) {
            Image(icon: icon).glyph(size).foregroundStyle(theme.color(.textTertiary))
        }
    }

    static func chevronWidth(_ theme: Theme) -> CGFloat {
        CGFloat(theme.metrics.caption)
    }

    static func draw(_ picture: Picture?, at origin: NSPoint) {
        guard let picture, let context = NSGraphicsContext.current?.cgContext else { return }
        context.saveGState()
        context.translateBy(x: origin.x, y: origin.y + picture.size.height)
        context.scaleBy(x: 1, y: -1)
        context.draw(picture.image, in: CGRect(origin: .zero, size: picture.size))
        context.restoreGState()
    }

    static func dot(_ style: DotStyle, in box: NSRect, theme: Theme, step: Int, scale: CGFloat) {
        draw(dotImage(style, size: box.size, theme: theme, step: step, scale: scale), at: box.origin)
    }

    static func dotImage(_ style: DotStyle, size: NSSize, theme: Theme, step: Int, scale: CGFloat) -> Picture? {
        switch style {
        case .filled(let color):
            image(.filled, [theme.nsColor(color)], size: size, scale: scale) { Circle().fill(theme.color(color)) }
        case .hollow(let color):
            image(.hollow, [theme.nsColor(color)], size: size, scale: scale) { Circle().strokeBorder(theme.color(color)) }
        case .symbol(let name, let color):
            symbol(name, color: theme.nsColor(color), box: size, scale: scale)
        case .spinner:
            image(.icon(.spinner), [theme.nsColor(.textSecondary)], detail: step, size: size, scale: scale) {
                Image(icon: .spinner).resizable().scaledToFit().foregroundStyle(theme.color(.textSecondary))
                    .rotationEffect(.degrees(Double(step) * Spinner.degreesPerStep))
            }
        }
    }

    static func warm(theme: Theme, scale: CGFloat) {
        let (s2, s3) = (theme.spacing(2), theme.spacing(3))
        for expanded in [false, true] {
            _ = chevron(expanded, theme: theme, box: NSSize(width: s3, height: CGFloat(theme.metrics.h32)), scale: scale)
            _ = chevron(expanded, theme: theme, box: NSSize(width: chevronWidth(theme), height: CGFloat(theme.metrics.h28)), scale: scale)
        }
        for status in [HostStatus.idle, .connected(sessions: 1), .loginFailed(reason: "")] {
            _ = dotImage(.host(status), size: NSSize(width: s2, height: s2), theme: theme, step: 0, scale: scale)
        }
    }
}

class SidebarCell: NSView {
    let chevron = CALayer()
    var onPress: (@MainActor (SidebarPart) -> Void)?
    var onAdjust: (@MainActor (Bool) -> Void)?
    var onMenu: (@MainActor () -> Void)?
    private(set) var theme: Theme?

    override init(frame: NSRect) {
        super.init(frame: frame)
        layerContentsRedrawPolicy = .onSetNeedsDisplay
    }

    required init?(coder: NSCoder) {
        nil
    }

    override var isFlipped: Bool {
        true
    }

    override var wantsUpdateLayer: Bool {
        false
    }

    override var needsUpdateConstraints: Bool {
        get { false }
        set {}
    }

    var scale: CGFloat {
        window?.backingScaleFactor ?? NSScreen.main?.backingScaleFactor ?? 2
    }

    func adopt(_ theme: Theme) -> Bool {
        guard theme != self.theme else { return false }
        self.theme = theme
        return true
    }

    func part(at point: NSPoint) -> SidebarPart? {
        nil
    }

    func focusRect(_ part: SidebarPart) -> NSRect? {
        nil
    }

    func element(_ part: SidebarPart) -> Any? {
        self
    }

    func parentSpace(_ rect: NSRect) -> NSRect {
        NSRect(x: rect.minX, y: bounds.height - rect.maxY, width: rect.width, height: rect.height)
    }

    func screen(_ rect: NSRect) -> NSRect {
        window?.convertToScreen(convert(rect, to: nil)) ?? .zero
    }

    func hoverPart(at point: NSPoint) -> SidebarPart? {
        part(at: point)
    }

    func hover(_ part: SidebarPart?, animated: Bool) {}

    override func isAccessibilitySelectorAllowed(_ selector: Selector) -> Bool {
        switch selector {
        case #selector(accessibilityPerformPress): onPress != nil
        case #selector(accessibilityPerformIncrement), #selector(accessibilityPerformDecrement): onAdjust != nil
        case #selector(accessibilityPerformShowMenu): onMenu != nil
        default: super.isAccessibilitySelectorAllowed(selector)
        }
    }

    override func accessibilityPerformShowMenu() -> Bool {
        onMenu?()
        return onMenu != nil
    }

    func turn(_ expanded: Bool?, box: NSSize, x: CGFloat, y: CGFloat = 0, hidden: Bool = false, from old: Bool?) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        defer { CATransaction.commit() }
        guard let theme, let expanded, let picture = SidebarDraw.chevron(expanded, theme: theme, box: box, scale: scale) else {
            chevron.isHidden = true
            return
        }
        chevron.isHidden = hidden
        chevron.contents = picture.image
        chevron.frame = NSRect(origin: NSPoint(x: x, y: y), size: picture.size)
        guard let old, old != expanded else { return chevron.removeAnimation(forKey: "turn") }
        let now = chevron.presentation()?.value(forKeyPath: "transform.rotation.z") as? CGFloat ?? 0
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = now + (expanded ? 1 : -1) * CGFloat.pi / 2
        turn.toValue = 0
        turn.duration = expanded ? theme.motion.expand : theme.motion.collapse
        turn.timingFunction = theme.motion.enter.timingFunction
        chevron.add(turn, forKey: "turn")
    }

    override func accessibilityPerformPress() -> Bool {
        onPress?(.main)
        return onPress != nil
    }

    override func accessibilityPerformIncrement() -> Bool {
        onAdjust?(true)
        return onAdjust != nil
    }

    override func accessibilityPerformDecrement() -> Bool {
        onAdjust?(false)
        return onAdjust != nil
    }
}

final class ItemCell: SidebarCell {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-item")

    enum Leading: Equatable {
        case symbol(Icon)
        case dot(DotStyle)
    }

    struct Content: Equatable {
        var title: String
        var identifier: String
        var leading: Leading
        var selected = false
        var count: String?
        var status: SidebarTint?
        var bell = false
        var usage: SidebarTint?
        var dim = false
        var detail: String?
        var depth = 0
        var expanded: Bool?
        var step = 0
    }

    private(set) var content: Content?
    private var hovering = false
    private var title = NSAttributedString()
    private var trailing: [(text: NSAttributedString, width: CGFloat, font: NSFont)] = []
    private var titleFont = SidebarDraw.font(12)

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        wantsLayer = true
        layer?.cornerCurve = .continuous
        layer?.addSublayer(chevron)
        setAccessibilityElement(true)
        setAccessibilityRole(.button)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ content: Content, theme: Theme, animated: Bool = false) {
        let restyled = adopt(theme)
        if self.content?.step != content.step {
            self.content?.step = content.step
            needsDisplay = true
        }
        guard restyled || content != self.content else { return }
        let old = self.content
        self.content = content
        if restyled || old?.expanded != content.expanded || old?.depth != content.depth {
            turn(from: animated && old?.identifier == content.identifier ? old?.expanded : nil)
        }
        if restyled || old?.title != content.title || old?.selected != content.selected || old?.dim != content.dim {
            let body = SidebarDraw.body(theme)
            titleFont = content.selected ? SidebarDraw.font(body.pointSize, weight: .medium, family: theme.uiFamily) : body
            let color: ThemeColorName = content.selected ? .textEmphasis : content.dim ? .textTertiary : .text
            title = SidebarDraw.text(content.title, titleFont, theme.nsColor(color))
        }
        if restyled || old?.count != content.count || old?.status != content.status || old?.usage != content.usage {
            let scale = scale
            let small = SidebarDraw.small(theme)
            let mono = SidebarDraw.font(CGFloat(theme.metrics.caption), mono: true)
            var trailing: [(NSAttributedString, CGFloat, NSFont)] = []
            if let count = content.count {
                let font = theme.font(.numeric)
                let text = SidebarDraw.text(count, font, theme.nsColor(.textTertiary))
                trailing.append((text, SidebarDraw.width(text, scale: scale), font))
            }
            for (tint, font) in [(content.status, small), (content.usage, mono)] {
                guard let tint else { continue }
                let text = SidebarDraw.text(tint.text, font, theme.nsColor(tint.color))
                trailing.append((text, SidebarDraw.width(text, scale: scale), font))
            }
            self.trailing = trailing
        }
        setAccessibilityLabel(content.title)
        setAccessibilityValue(content.detail ?? "")
        setAccessibilityIdentifier(content.identifier)
        setAccessibilitySelected(content.selected)
        needsLayout = true
        fill(animated: false)
        needsDisplay = true
    }

    override func hover(_ part: SidebarPart?, animated: Bool) {
        guard hovering != (part != nil) else { return }
        hovering = part != nil
        fill(animated: animated)
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        turn(from: nil)
    }

    private func turn(from old: Bool?) {
        guard let theme else { return }
        turn(content?.expanded, box: NSSize(width: theme.spacing(3), height: CGFloat(theme.metrics.h32)), x: indent, from: old)
    }

    private func fill(animated: Bool) {
        guard let theme, let content, let layer else { return }
        let color = hovering && !content.selected ? theme.nsColor(.hoverRow).cgColor : nil
        layer.cornerRadius = CGFloat(theme.metrics.radiusPanel)
        guard layer.backgroundColor != color else { return }
        if animated {
            let fade = CABasicAnimation(keyPath: "backgroundColor")
            fade.fromValue = layer.presentation()?.backgroundColor ?? layer.backgroundColor
            fade.toValue = color
            fade.duration = theme.motion.instant
            fade.timingFunction = theme.motion.enter.timingFunction
            layer.add(fade, forKey: "hover")
        } else {
            layer.removeAnimation(forKey: "hover")
        }
        layer.backgroundColor = color
    }

    private var indent: CGFloat {
        guard let theme, let content else { return 0 }
        return CGFloat(content.depth) * theme.spacing(3)
    }

    private var buttonX: CGFloat {
        guard let theme, let content else { return 0 }
        return indent + (content.expanded == nil ? 0 : theme.spacing(3))
    }

    private var chevronEnd: CGFloat {
        guard let theme, content?.expanded != nil else { return buttonX }
        return max(buttonX, indent + CGFloat(theme.metrics.h24))
    }

    override func part(at point: NSPoint) -> SidebarPart? {
        point.x < indent ? nil : point.x < chevronEnd ? .chevron : .main
    }

    override func hoverPart(at point: NSPoint) -> SidebarPart? {
        .main
    }

    override func focusRect(_ part: SidebarPart) -> NSRect? {
        NSRect(x: buttonX, y: 0, width: bounds.width - buttonX, height: bounds.height)
    }

    override func accessibilityFrame() -> NSRect {
        screen(NSRect(x: indent, y: 0, width: bounds.width - indent, height: bounds.height))
    }

    override func layout() {
        super.layout()
        guard let theme, let content else { return }
        let x = buttonX + theme.spacing(1) + theme.spacing(3) + theme.spacing(2)
        var clippedDetail = false
        let end = trailingEdge(theme, start: x) { item, _, width in
            if item.width > width { clippedDetail = true }
        }
        let width = end - 2 * theme.spacing(2) - x - (content.bell ? theme.spacing(3) + theme.spacing(1) : 0)
        let text = content.detail.map { "\(content.title) · \($0)" } ?? content.title
        let clipped = TooltipVisibility.truncated.shows(ideal: SidebarDraw.width(title, scale: scale), available: width)
        setRokanTooltip(clipped || clippedDetail ? text : nil, theme: theme)
    }

    private func trailingEdge(
        _ theme: Theme, start: CGFloat, place: ((text: NSAttributedString, width: CGFloat, font: NSFont), CGFloat, CGFloat) -> Void
    ) -> CGFloat {
        let gap = theme.spacing(2)
        var right = bounds.width - theme.spacing(1)
        for item in trailing.reversed() {
            let width = min(item.width, (right - start) / 2)
            place(item, right - width, width)
            right -= width + gap
        }
        return right + gap
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        let (height, s1, s2, s3) = (bounds.height, theme.spacing(1), theme.spacing(2), theme.spacing(3))
        var x = buttonX + s1
        let box = NSRect(x: x, y: (height - s3) / 2, width: s3, height: s3)
        switch content.leading {
        case .symbol(let name):
            SidebarDraw.draw(
                SidebarDraw.symbol(name, color: theme.nsColor(.textSecondary), box: box.size, scale: scale), at: box.origin
            )
        case .dot(let style):
            SidebarDraw.dot(style, in: box.insetBy(dx: (s3 - s2) / 2, dy: (s3 - s2) / 2), theme: theme, step: content.step, scale: scale)
        }
        x += s3 + s2
        var end = trailingEdge(theme, start: x) { item, left, width in
            SidebarDraw.draw(item.text, x: left, y: (height - SidebarDraw.lineHeight(item.font)) / 2, width: width, font: item.font)
        }
        if content.bell {
            end -= s3 + s1
            let bell = SidebarDraw.symbol(.bell, color: theme.nsColor(.statusAlert), box: box.size, scale: scale)
            SidebarDraw.draw(bell, at: NSPoint(x: end, y: box.minY))
        }
        SidebarDraw.draw(title, x: x, y: (height - SidebarDraw.lineHeight(titleFont)) / 2, width: end - s2 - s2 - x, font: titleFont)
    }
}

final class TitleCell: SidebarCell {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-title")

    struct Content: Equatable {
        let title: String
        let add: String?
        let addLabel: String?
    }

    private(set) var content: Content?
    private var title = NSAttributedString()
    private let heading = NSAccessibilityElement()
    private let button = SidebarPartElement()

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        setAccessibilityElement(false)
        heading.setAccessibilityRole(NSAccessibility.Role(rawValue: "AXHeading"))
        heading.setAccessibilityParent(self)
        button.setAccessibilityRole(.button)
        button.setAccessibilityParent(self)
        button.press = { [weak self] in self?.onPress?(.add) }
    }

    required init?(coder: NSCoder) {
        nil
    }

    static func height(_ theme: Theme) -> CGFloat {
        theme.spacing(3) + SidebarDraw.lineHeight(SidebarDraw.small(theme)) + theme.spacing(1)
    }

    func show(_ content: Content, theme: Theme) {
        guard adopt(theme) || content != self.content else { return }
        self.content = content
        title = theme.groupLabel(content.title, style: SidebarDraw.paragraphs[.byTruncatingTail]!)
        heading.setAccessibilityLabel(content.title)
        button.setAccessibilityLabel(content.addLabel)
        button.setAccessibilityIdentifier(content.add)
        needsDisplay = true
        needsLayout = true
    }

    private var textRect: NSRect {
        guard let theme else { return .zero }
        let font = SidebarDraw.small(theme)
        let width = min(SidebarDraw.width(title, scale: scale), max(addRect?.minX ?? bounds.width, 0) - theme.spacing(1))
        return NSRect(x: theme.spacing(1), y: theme.spacing(3), width: max(width, 0), height: SidebarDraw.lineHeight(font))
    }

    private var addRect: NSRect? {
        guard let theme, content?.add != nil else { return nil }
        let (s1, s2) = (theme.spacing(1), theme.spacing(2))
        let line = SidebarDraw.lineHeight(SidebarDraw.small(theme))
        return NSRect(x: bounds.width - s1 - s2, y: theme.spacing(3) + (line - s2) / 2, width: s2, height: s2)
    }

    override func part(at point: NSPoint) -> SidebarPart? {
        guard let theme, let addRect else { return nil }
        let grow = min(addRect.width - CGFloat(theme.metrics.h24), 0) / 2
        return addRect.insetBy(dx: grow, dy: grow).contains(point) ? .add : nil
    }

    override func focusRect(_ part: SidebarPart) -> NSRect? {
        part == .add ? addRect : nil
    }

    override func element(_ part: SidebarPart) -> Any? {
        part == .add ? button : nil
    }

    override func accessibilityChildren() -> [Any]? {
        heading.setAccessibilityFrameInParentSpace(parentSpace(textRect))
        guard let addRect else { return [heading] }
        button.setAccessibilityFrameInParentSpace(parentSpace(addRect))
        return [heading, button]
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme else { return }
        let rect = textRect
        SidebarDraw.draw(title, x: rect.minX, y: rect.minY, width: rect.width, font: theme.font(.groupLabel))
        if let addRect {
            SidebarDraw.draw(SidebarDraw.symbol(.plus, color: theme.nsColor(.textTertiary), box: addRect.size, scale: scale), at: addRect.origin)
        }
    }
}

final class HeadingCell: SidebarCell {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-heading")

    struct Content: Equatable {
        let name: String
        let identifier: String
        let depth: Int
        let expanded: Bool
    }

    private(set) var content: Content?
    private var hovering = false
    private var name = NSAttributedString()

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        wantsLayer = true
        layer?.cornerCurve = .continuous
        layer?.addSublayer(chevron)
        setAccessibilityElement(true)
        setAccessibilityRole(NSAccessibility.Role(rawValue: "AXHeading"))
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ content: Content, theme: Theme, animated: Bool = false) {
        let restyled = adopt(theme)
        guard restyled || content != self.content else { return }
        let old = self.content
        self.content = content
        if restyled || old?.expanded != content.expanded {
            turn(from: animated && old?.identifier == content.identifier ? old?.expanded : nil)
        }
        name = theme.groupLabel(content.name, style: SidebarDraw.paragraphs[.byTruncatingTail]!)
        setAccessibilityLabel(content.name)
        setAccessibilityIdentifier(content.identifier)
        needsDisplay = true
    }

    override func hover(_ part: SidebarPart?, animated: Bool) {
        guard hovering != (part != nil) else { return }
        hovering = part != nil
        turn(from: nil)
        needsDisplay = true
    }

    override func setFrameSize(_ size: NSSize) {
        let resized = size.width != frame.width
        super.setFrameSize(size)
        if resized { turn(from: nil) }
    }

    override func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        turn(from: nil)
    }

    private func turn(from old: Bool?) {
        guard let theme else { return }
        let width = SidebarDraw.chevronWidth(theme)
        turn(
            content?.expanded, box: NSSize(width: width, height: CGFloat(theme.metrics.h28)),
            x: bounds.width - theme.spacing(1) - width, y: CGFloat(theme.metrics.groupOffset), hidden: !hovering, from: old
        )
    }

    override func part(at point: NSPoint) -> SidebarPart? {
        .main
    }

    override func focusRect(_ part: SidebarPart) -> NSRect? {
        bounds
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        let font = theme.font(.groupLabel)
        let (height, s1) = (bounds.height, theme.spacing(1))
        let x = s1 + CGFloat(content.depth) * theme.spacing(3)
        let end = hovering ? bounds.width - s1 - SidebarDraw.chevronWidth(theme) : bounds.width
        SidebarDraw.draw(name, x: x, y: (height - SidebarDraw.lineHeight(font)) / 2 + CGFloat(theme.metrics.groupOffset), width: end - s1 - s1 - x, font: font)
    }
}

final class ForwardCell: SidebarCell {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-forward")

    struct Content: Equatable {
        let link: String
        let help: String
        let identifier: String
        let dot: DotStyle
        var step = 0
    }

    private(set) var content: Content?
    private var link = NSAttributedString()
    private var linkWidth: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
    }

    required init?(coder: NSCoder) {
        nil
    }

    override func focusRect(_ part: SidebarPart) -> NSRect? {
        bounds
    }

    func show(_ content: Content, theme: Theme) {
        guard adopt(theme) || content != self.content else { return }
        self.content = content
        link = SidebarDraw.text(content.link, Self.font(theme), theme.nsColor(.textSecondary), .byTruncatingMiddle)
        linkWidth = SidebarDraw.width(link, scale: scale)
        setAccessibilityValue(content.link)
        setRokanTooltip(content.help, theme: theme)
        setAccessibilityIdentifier(content.identifier)
        needsDisplay = true
    }

    private static func font(_ theme: Theme) -> NSFont {
        SidebarDraw.font(CGFloat(theme.metrics.caption), mono: true)
    }

    override func accessibilityFrame() -> NSRect {
        guard let theme else { return screen(bounds) }
        let (s1, s2, s3) = (theme.spacing(1), theme.spacing(2), theme.spacing(3))
        let line = SidebarDraw.lineHeight(Self.font(theme))
        let x = s1 + (s3 - s2) / 2
        let end = min(s1 + s3 + s2 + linkWidth, bounds.width - s1)
        return screen(NSRect(x: x, y: (bounds.height - line) / 2, width: end - x, height: line))
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        let (height, s1, s2, s3) = (bounds.height, theme.spacing(1), theme.spacing(2), theme.spacing(3))
        let box = NSRect(x: s1 + (s3 - s2) / 2, y: (height - s2) / 2, width: s2, height: s2)
        SidebarDraw.dot(content.dot, in: box, theme: theme, step: content.step, scale: scale)
        let x = s1 + s3 + s2
        let font = Self.font(theme)
        SidebarDraw.draw(link, x: x, y: (height - SidebarDraw.lineHeight(font)) / 2, width: bounds.width - s1 - x, font: font)
    }
}

final class ChipsCell: SidebarCell {
    static let reuse = NSUserInterfaceItemIdentifier("sidebar-tags")

    struct Chip {
        let tag: TagCount
        let title: NSAttributedString
        let count: NSAttributedString
        let titleWidth: CGFloat
        let width: CGFloat
        let element: SidebarPartElement
    }

    private(set) var content: ([TagCount], String?)?
    private var chips: [Chip] = []
    private var frames: [NSRect] = []
    private var hovered: String?

    override init(frame: NSRect) {
        super.init(frame: frame)
        identifier = Self.reuse
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) {
        nil
    }

    static func layout(_ widths: [CGFloat], width: CGFloat, theme: Theme) -> (frames: [NSRect], height: CGFloat) {
        let (s1, height) = (theme.spacing(1), CGFloat(theme.metrics.h24))
        let available = width - 2 * s1
        var frames: [NSRect] = []
        var (x, y) = (CGFloat(0), CGFloat(0))
        for chip in widths {
            if x > 0, x + chip > available {
                x = 0
                y += height + s1
            }
            frames.append(NSRect(x: s1 + x, y: y, width: chip, height: height))
            x += chip + s1
        }
        return (frames, frames.isEmpty ? 0 : y + height)
    }

    static func widths(_ tags: [TagCount], theme: Theme, scale: CGFloat) -> [CGFloat] {
        tags.map { tag in
            let font = SidebarDraw.small(theme)
            let title = SidebarDraw.width(SidebarDraw.text(tag.name, font, .black), scale: scale)
            let count = SidebarDraw.width(SidebarDraw.text(SidebarModel.count(tag.count), theme.font(.numericSmall), .black), scale: scale)
            return 2 * theme.spacing(2) + title + theme.spacing(1) + count
        }
    }

    func show(_ tags: [TagCount], selected: String?, theme: Theme) {
        guard adopt(theme) || content?.0 != tags || content?.1 != selected else { return }
        content = (tags, selected)
        let font = SidebarDraw.small(theme)
        let scale = scale
        chips = tags.map { tag in
            let picked = tag.name == selected
            let title = SidebarDraw.text(tag.name, font, theme.nsColor(picked ? .textEmphasis : .textSecondary))
            let count = SidebarDraw.text(SidebarModel.count(tag.count), theme.font(.numericSmall), theme.nsColor(.textTertiary))
            let titleWidth = SidebarDraw.width(title, scale: scale)
            let element = SidebarPartElement()
            element.setAccessibilityRole(.button)
            element.setAccessibilityParent(self)
            element.setAccessibilityLabel("\(tag.name), \(SidebarModel.count(tag.count))")
            element.setAccessibilityIdentifier("sidebar-tag-\(tag.name)")
            element.setAccessibilitySelected(picked)
            element.press = { [weak self] in self?.onPress?(.chip(tag.name)) }
            let width = 2 * theme.spacing(2) + titleWidth + theme.spacing(1) + SidebarDraw.width(count, scale: scale)
            return Chip(tag: tag, title: title, count: count, titleWidth: titleWidth, width: width, element: element)
        }
        needsLayout = true
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        guard let theme else { return }
        frames = Self.layout(chips.map(\.width), width: bounds.width, theme: theme).frames
        for (chip, frame) in zip(chips, frames) { chip.element.setAccessibilityFrameInParentSpace(parentSpace(frame)) }
        needsDisplay = true
    }

    override func hover(_ part: SidebarPart?, animated: Bool) {
        let name: String? = if case .chip(let name) = part { name } else { nil }
        guard name != hovered else { return }
        hovered = name
        needsDisplay = true
    }

    override func part(at point: NSPoint) -> SidebarPart? {
        guard let index = frames.firstIndex(where: { $0.contains(point) }), chips.indices.contains(index) else { return nil }
        return .chip(chips[index].tag.name)
    }

    override func focusRect(_ part: SidebarPart) -> NSRect? {
        guard case .chip(let name) = part, let index = chips.firstIndex(where: { $0.tag.name == name }), frames.indices.contains(index)
        else { return nil }
        return frames[index]
    }

    override func element(_ part: SidebarPart) -> Any? {
        guard case .chip(let name) = part else { return nil }
        return chips.first { $0.tag.name == name }?.element
    }

    override func accessibilityChildren() -> [Any]? {
        chips.map(\.element)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        let font = SidebarDraw.small(theme)
        let (s1, s2) = (theme.spacing(1), theme.spacing(2))
        let line = SidebarDraw.lineHeight(font)
        for (chip, frame) in zip(chips, frames) {
            let picked = chip.tag.name == content.1
            let fill = theme.nsColor(picked ? .selectionSegment : hovered == chip.tag.name ? .hoverButton : .control)
            let stroke = theme.nsColor(picked ? .textTertiary : .border)
            SidebarDraw.draw(SidebarDraw.image(.chip, [fill, stroke], size: frame.size, scale: scale) {
                Capsule().fill(Color(nsColor: fill)).overlay(Capsule().strokeBorder(Color(nsColor: stroke)))
            }, at: frame.origin)
            let y = frame.minY + (frame.height - line) / 2
            SidebarDraw.draw(chip.title, x: frame.minX + s2, y: y, width: chip.titleWidth, font: font)
            let countX = frame.minX + s2 + chip.titleWidth + s1
            SidebarDraw.draw(chip.count, x: countX, y: y, width: frame.maxX - s2 - countX, font: theme.font(.numericSmall))
        }
    }
}

final class SidebarPartElement: NSAccessibilityElement {
    nonisolated(unsafe) var press: (@MainActor @Sendable () -> Void)?

    override func accessibilityPerformPress() -> Bool {
        guard let press else { return false }
        MainActor.assumeIsolated { press() }
        return true
    }
}
