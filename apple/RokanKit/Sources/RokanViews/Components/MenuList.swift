// Draw the panel in SwiftUI because cacheDisplay skips the scroll view layer’s fill and border.
// AppKit rows expose AXMenu and AXMenuItem roles, including for VoiceOver presses.
// The dropdown host owns placement and dismissal. Submenu anchors follow their scrolled parent row.
// Escape cancels, which hands focus back to the trigger where the request asks for it; a pick or a click outside
// only dismisses. A choice that keeps the menu open runs at once, so several can be checked in a row.
// Titles are measured when the menu opens or the font changes, not with every row the pointer crosses; other titles
// dismiss the menu. A title that is cut is shown whole in the tooltip of its row.
import AppKit
import RokanKit
import SwiftUI

struct ActionMenuLayer: View {
    let title: String
    let entries: [MenuEntry]
    let button: CGRect
    let bounds: CGSize
    @Binding var closing: Bool
    let cancel: @MainActor () -> Void
    let dismiss: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var selected: Int?
    @State private var child: Int?
    @State private var pointer = true
    @State private var submenu = false
    @State private var scroll: CGFloat = 0
    @State private var measured = MeasuredMenu()
    @FocusState private var focused: Bool

    private var children: [MenuEntry] {
        guard submenu, let selected, entries.indices.contains(selected) else { return [] }
        return entries[selected].children
    }

    var body: some View {
        let theme = settings.theme
        let main = MenuList(title: title, entries: entries, selected: selected, closing: $closing, pointer: pointer, hover: highlight,
                            pick: activate, scroll: { scroll = $0 })
        let frame = Dropdown.listFrame(button: button, size: measured.size(of: main, theme), gap: theme.spacing(0), bounds: bounds)
        ZStack(alignment: .topLeading) {
            main.frame(width: frame.width, height: frame.height).modifier(DropdownSurface())
                .modifier(PopupSurface(button: button, frame: frame))
                .offset(x: frame.minX, y: frame.minY)
            PopupHost(presented: !children.isEmpty) {
                if let selected, !children.isEmpty {
                    let list = MenuList(title: entries[selected].title, entries: children, selected: child, closing: $closing,
                                        pointer: pointer, hover: { child = $0; pointer = true }, pick: { index in
                                            if children.indices.contains(index) { run(children[index]) }
                                        })
                    let size = list.size(theme)
                    let width = min(size.width, bounds.width)
                    let height = min(size.height, bounds.height)
                    let x = frame.maxX + width <= bounds.width ? frame.maxX : max(0, frame.minX - width)
                    let y = frame.minY + main.offset(selected, theme) - scroll
                    let origin = CGRect(x: x < frame.minX ? frame.minX : frame.maxX, y: y, width: 0, height: 0)
                    let childFrame = CGRect(x: x, y: min(max(0, y), bounds.height - height), width: width, height: height)
                    list.frame(width: width, height: height).modifier(DropdownSurface())
                        .modifier(PopupSurface(button: origin, frame: childFrame))
                        .offset(x: x, y: childFrame.minY)
                }
            }
        }
        .focusable(interactions: .edit).focused($focused).focusEffectDisabled()
        .onAppear { focused = true }
        .onChange(of: focused) { old, new in if old && !new { dismiss() } }
        .onMoveCommand { direction in
            guard !closing else { return }
            switch direction {
            case .up, .down:
                if children.isEmpty {
                    selected = step(entries, selected, direction)
                    submenu = false
                } else {
                    child = step(children, child, direction)
                }
            case .right:
                if let selected, children.isEmpty { expand(selected) }
            case .left: submenu = false; child = nil
            default: break
            }
            pointer = false
        }
        .onKeyPress(keys: [.return, .space], phases: .down) { _ in
            guard !closing else { return .handled }
            pointer = false
            if !children.isEmpty {
                if let child, children.indices.contains(child) { run(children[child]) }
            } else if let selected, entries.indices.contains(selected) { activate(selected) }
            return .handled
        }
        .onExitCommand(perform: cancel)
        .onChange(of: entries.map(\.title)) { dismiss() }
        .frame(width: bounds.width, height: bounds.height, alignment: .topLeading)
    }

    private func step(_ items: [MenuEntry], _ current: Int?, _ direction: MoveCommandDirection) -> Int? {
        let enabled = items.indices.filter { items[$0].enabled }
        if direction == .down { return enabled.first { $0 > (current ?? -1) } ?? enabled.first }
        return enabled.last { $0 < (current ?? items.count) } ?? enabled.last
    }

    private func expand(_ index: Int) {
        guard entries.indices.contains(index), entries[index].enabled, !entries[index].children.isEmpty else { return }
        selected = index
        submenu = true
        child = children.firstIndex(where: \.enabled)
    }

    private func highlight(_ index: Int) {
        pointer = true
        selected = index
        submenu = entries[index].enabled && !entries[index].children.isEmpty
        child = nil
    }

    private func activate(_ index: Int) {
        if entries[index].children.isEmpty { run(entries[index]) } else { expand(index) }
    }

    private func run(_ item: MenuEntry) {
        guard item.enabled, !closing else { return }
        if item.keepsOpen { return item.action() }
        dismiss()
        Task { item.action() }
    }
}

@MainActor private final class MeasuredMenu {
    private var font: NSFont?
    private var size = CGSize.zero

    func size(of menu: MenuList, _ theme: Theme) -> CGSize {
        if font != theme.font(.body) { (font, size) = (theme.font(.body), menu.size(theme)) }
        return size
    }
}

struct MenuList: NSViewRepresentable {
    let title: String
    let entries: [MenuEntry]
    let selected: Int?
    var closing: Binding<Bool> = .constant(false)
    var pointer = true
    @ControlMotion private var motion
    @Environment(\.popupPhase) private var phase
    let hover: (Int) -> Void
    let pick: (Int) -> Void
    var scroll: (CGFloat) -> Void = { _ in }
    @Environment(SettingsStore.self) private var settings

    func offset(_ index: Int, _ theme: Theme) -> CGFloat {
        entries.prefix(index).reduce(0) { $0 + ($1.divider ? theme.spacing(1) : CGFloat(theme.metrics.h28)) }
    }

    static func key(_ entry: MenuEntry) -> String {
        entry.children.isEmpty ? entry.shortcut ?? "" : "›"
    }

    func size(_ theme: Theme) -> CGSize {
        let font = theme.font(.body)
        let widest = entries.map { entry in
            let title = (entry.title as NSString).size(withAttributes: [.font: font]).width
            let key = (Self.key(entry) as NSString).size(withAttributes: [.font: theme.font(.small)]).width
            return title + key + CGFloat(entry.indent) * theme.spacing(2)
        }.max() ?? 0
        let row = ceil(widest) + CGFloat(theme.metrics.icon) + 4 * theme.spacing(1) + 2 * theme.spacing(0)
        return CGSize(width: min(max(row, theme.spacing(6) * 5), theme.spacing(6) * 10),
                      height: height(theme))
    }

    private func height(_ theme: Theme) -> CGFloat { offset(entries.count, theme) + 2 * theme.spacing(0) }

    func makeNSView(context: Context) -> NSScrollView {
        let view = Scroll()
        view.drawsBackground = false
        view.hasVerticalScroller = true
        view.autohidesScrollers = true
        view.scrollerStyle = .overlay
        view.documentView = List()
        return view
    }

    func updateNSView(_ view: NSScrollView, context: Context) {
        guard let list = view.documentView as? List else { return }
        let theme = settings.theme
        view.styleOverlayScrollers(theme, fade: .panelRaised)
        list.update(self, theme: theme, width: view.contentSize.width)
    }

    private final class Scroll: NSScrollView {
        override func layout() {
            super.layout()
            if let list = documentView as? List, list.frame.width != contentSize.width {
                list.setFrameSize(CGSize(width: contentSize.width, height: list.frame.height))
                list.layoutRows()
            }
        }
    }

    final class List: NSView {
        override var isFlipped: Bool { true }
        private var previous: Int?
        private var model: MenuList?
        private var theme: Theme?

        func update(_ value: MenuList, theme: Theme, width: CGFloat) {
            self.theme = theme
            model = value
            setAccessibilityElement(true)
            setAccessibilityRole(.menu)
            setAccessibilityLabel(value.title)
            if subviews.count != value.entries.count {
                subviews = value.entries.indices.map { _ in Row() }
                setAccessibilityChildren(subviews)
            }
            let size = CGSize(width: width, height: value.height(theme))
            if frame.size != size { setFrameSize(size) }
            layoutRows()
            if let selected = value.selected, selected != previous, subviews.indices.contains(selected) {
                scrollToVisible(subviews[selected].frame.insetBy(dx: 0, dy: value.pointer ? 0 : -CGFloat(theme.metrics.edgeFade)))
                if value.entries[selected].enabled { NSAccessibility.post(element: subviews[selected], notification: .focusedUIElementChanged) }
            }
            previous = value.selected
        }

        func layoutRows() {
            guard let menu = model, let theme else { return }
            let inset = theme.spacing(0)
            let motion = menu.motion
            let available = { !menu.closing.wrappedValue && menu.phase != .didDisappear }
            var y = inset
            for (index, entry) in menu.entries.enumerated() {
                guard let row = subviews[index] as? Row else { continue }
                let height = entry.divider ? theme.spacing(1) : CGFloat(theme.metrics.h28)
                row.frame = CGRect(x: inset, y: y, width: max(0, bounds.width - 2 * inset), height: height)
                row.configure(entry, theme: theme, active: menu.selected == index, fill: MenuPointer.fill(pointer: menu.pointer), motion: motion,
                              available: available, hover: { [weak self] in
                    menu.scroll(self?.visibleRect.minY ?? 0)
                    menu.hover(index)
                }, pick: { menu.pick(index) })
                y += height
            }
        }
    }

    final class Row: NSView {
        private var entry: MenuEntry?
        private var theme: Theme?
        private var active = false
        private(set) var fill = ThemeColorName.selectionNav
        private var hover: (() -> Void)?
        private var pick: (() -> Void)?
        private var available: (() -> Bool)?
        private var fitted: CGFloat = 0
        private var cut = false

        func configure(_ entry: MenuEntry, theme: Theme, active: Bool, fill: ThemeColorName, motion: Motion,
                       available: @escaping () -> Bool, hover: @escaping () -> Void, pick: @escaping () -> Void) {
            self.available = available
            if active != self.active {
                layer?.removeAnimation(forKey: "leave")
                if !active, self.entry?.enabled == true, let fade = motion.basic("backgroundColor") {
                    fade.fromValue = theme.nsColor(self.fill).cgColor
                    fade.toValue = NSColor.clear.cgColor
                    fade.duration = motion.tokens.press
                    fade.timingFunction = motion.tokens.enter.timingFunction
                    layer?.cornerRadius = CGFloat(theme.metrics.radiusPanel)
                    layer?.add(fade, forKey: "leave")
                }
            }
            if fill != self.fill { needsDisplay = true }
            if bounds.width > 0, bounds.width != fitted || entry.title != self.entry?.title {
                fitted = bounds.width
                cut = (entry.title as NSString).size(withAttributes: [.font: theme.font(.body)]).width > title(entry, theme).width
            }
            self.entry = entry
            self.theme = theme
            self.active = active
            self.fill = fill
            self.hover = hover
            self.pick = pick
            setRokanTooltip(entry.hint ?? (cut ? entry.title : nil), theme: theme)
            setAccessibilityElement(!entry.divider)
            setAccessibilityRole(.menuItem)
            setAccessibilityLabel(entry.title)
            setAccessibilityIdentifier(entry.identifier)
            setAccessibilityEnabled(entry.enabled)
            setAccessibilitySelected(active && entry.enabled)
            setAccessibilityValue(entry.checked ? "✓" : "")
            needsDisplay = true
        }

        override func updateTrackingAreas() {
            super.updateTrackingAreas()
            trackingAreas.forEach(removeTrackingArea)
            addTrackingArea(NSTrackingArea(rect: .zero, options: [.activeInActiveApp, .mouseEnteredAndExited, .inVisibleRect], owner: self))
        }

        override func mouseEntered(with event: NSEvent) { if available?() == true { hover?() } }
        override func mouseDown(with event: NSEvent) { _ = accessibilityPerformPress() }
        override func accessibilityPerformPress() -> Bool {
            guard entry?.enabled == true, available?() == true else { return false }
            pick?()
            return true
        }

        private func title(_ entry: MenuEntry, _ theme: Theme) -> (x: CGFloat, width: CGFloat) {
            let gap = theme.spacing(1)
            let x = 2 * gap + CGFloat(entry.indent) * theme.spacing(2) + CGFloat(theme.metrics.icon)
            let key = (MenuList.key(entry) as NSString).size(withAttributes: [.font: theme.font(.small)]).width
            return (x, max(0, bounds.maxX - 2 * gap - key - x))
        }

        override func draw(_ dirtyRect: NSRect) {
            guard let entry, let theme else { return }
            if entry.divider {
                theme.nsColor(.separator).setFill()
                NSRect(x: 0, y: bounds.midY, width: bounds.width, height: CGFloat(theme.metrics.separator)).fill()
                return
            }
            if active && entry.enabled {
                theme.nsColor(fill).setFill()
                let radius = CGFloat(theme.metrics.radiusPanel)
                NSBezierPath(roundedRect: bounds, xRadius: radius, yRadius: radius).fill()
            }
            let color = theme.nsColor(!entry.enabled ? .textTertiary : entry.danger ? .textAlert : .text)
            let gap = theme.spacing(1)
            let side = CGFloat(theme.metrics.icon)
            let left = gap + CGFloat(entry.indent) * theme.spacing(2)
            if let image = entry.image, let context = NSGraphicsContext.current?.cgContext {
                let rect = CGRect(x: left, y: bounds.midY - side / 2, width: side, height: side)
                context.beginTransparencyLayer(auxiliaryInfo: nil)
                image.draw(in: rect)
                color.setFill()
                rect.fill(using: .sourceAtop)
                context.endTransparencyLayer()
            } else if let icon = entry.glyph {
                NSImage.icon(icon, size: side, color: color).draw(in: CGRect(x: left, y: bounds.midY - side / 2, width: side, height: side))
            }
            let key = MenuList.key(entry) as NSString
            let attrs: [NSAttributedString.Key: Any] = [.font: theme.font(.small), .foregroundColor: theme.nsColor(.textTertiary)]
            let size = key.size(withAttributes: attrs)
            let right = bounds.maxX - gap - size.width
            key.draw(at: CGPoint(x: right, y: (bounds.height - size.height) / 2), withAttributes: attrs)
            let style = NSMutableParagraphStyle()
            style.lineBreakMode = entry.cutsMiddle ? .byTruncatingMiddle : .byTruncatingTail
            let (x, width) = self.title(entry, theme)
            if entry.isHeader {
                let title = theme.groupLabel(entry.title, style: style)
                let y = bounds.midY - title.size().height / 2 - CGFloat(theme.metrics.groupOffset)
                title.draw(in: CGRect(x: x, y: y, width: width, height: title.size().height))
                return
            }
            let font = theme.font(.body)
            let height = ceil(font.ascender - font.descender)
            (entry.title as NSString).draw(in: CGRect(x: x, y: (bounds.height - height) / 2, width: width, height: height),
                                          withAttributes: [.font: font, .foregroundColor: color, .paragraphStyle: style])
        }
    }
}
