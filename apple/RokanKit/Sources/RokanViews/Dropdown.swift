// Theme-scaled dropdowns and custom panels share a window overlay. Panel choices still define keyboard order.
// Recheck canOpen when publishing choices because the app may have locked since activation. Changing the target
// invalidates an open menu.
//
// Defer clicked picks one main-actor turn. Removing a SwiftUI button inside its own action can swallow the next
// click. Match the opening ID so delayed picks cannot reach a reopened menu. Keep focus in the list to intercept
// Escape and restore it on cancellation, but never steal it back when another view takes focus. An action menu returns
// focus to its trigger only on Escape: an outside click or the window losing key dismisses it where focus is.
//
// A popover keeps the focus behind its content, or every button in it would draw the ring of its focused parent. With
// hasField it leaves the focus to a field that takes it on appearing, and Escape with it. It is cut at the room beside
// its button, so content that can be higher reads popoverRoom and scrolls. What is higher than the room in a sheet
// opens in a window of its own (DropdownWindow).
//
// Choices of one group stand together below its name, a line above it; the name is no choice.
//
// A code stands in its own monospaced column before the title. With detailed, the field shows it and the detail as well.
//
// An arrow key scrolls to the row after the highlighted one in its direction, which keeps the highlighted row clear of the
// list's faded edges: a row is taller than the fade, and scrollTo ignores padding around the row it is given.
import AppKit
import RokanKit
import SwiftUI

struct DropdownRequest {
    let anchor: Anchor<CGRect>
    let choices: [Choice<String>]
    let selected: String
    let panel: DropdownPanel?
    let close: @MainActor (String?) -> Void
    let dismiss: @MainActor () -> Void
    var menu: ActionMenu?
    var point: CGPoint?
    var popover: (@MainActor () -> AnyView)?
    var hasField = false
}

extension [Choice<String>] {
    func heading(before index: Int) -> String? {
        self[index].group == (index > 0 ? self[index - 1].group : nil) ? nil : self[index].group
    }

    var lines: Int { count + indices.count { heading(before: $0) != nil } }
}

struct DropdownPanel {
    let content: @MainActor (_ highlighted: Binding<String?>, _ pick: @escaping @MainActor (String) -> Void) -> AnyView
}

struct DropdownKey: PreferenceKey {
    static var defaultValue: DropdownRequest? { nil }

    static func reduce(value: inout DropdownRequest?, nextValue: () -> DropdownRequest?) {
        value = value ?? nextValue()
    }
}

extension EnvironmentValues {
    @Entry var popoverRoom = CGFloat.infinity
}

extension View {
    func dropdownHost() -> some View {
        modifier(DropdownHost())
    }
}

private struct DropdownHost: ViewModifier {
    @State private var place = DropdownPlace()
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        content.background { MenuAnchor(place: place) }
        .background { TooltipMotion().accessibilityHidden(true) }
        .overlayPreferenceValue(DropdownKey.self) { request in
            PopupHost(presented: request != nil) {
                GeometryReader { proxy in
                    if let request {
                        let anchor = proxy[request.anchor]
                        let rect = request.point.map { CGRect(x: anchor.minX + $0.x, y: anchor.minY + $0.y, width: 0, height: 0) } ?? anchor
                        let room = max(proxy.size.height - rect.maxY, rect.minY) - settings.theme.spacing(0)
                        DropdownPresenter(request: request, button: rect, bounds: proxy.size,
                                          outside: place.inSheet && request.height(settings.theme) > room)
                    }
                }
            }
        }
        .overlayPreferenceValue(SearchListKey.self) { anchor in
            PopupHost(presented: anchor != nil) {
                GeometryReader { proxy in
                    if let anchor { SearchList(field: proxy[anchor], bounds: proxy.size) }
                }
            }
        }
        .overlayPreferenceValue(LatencyTipKey.self) { tip in
            if let tip {
                GeometryReader { proxy in LatencyTipLayer(tip: tip, chart: proxy[tip.anchor]) }
            }
        }
    }
}

struct Dropdown: View {
    let titleID: String
    let identifier: String
    let choices: [Choice<String>]
    let selected: String
    var canOpen: @MainActor () -> Bool = { true }
    var fills = false
    var detailed = false
    var displayTitle: String?
    let pick: @MainActor (String) -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @ControlMotion private var motion
    @State private var hovering = false

    static func step(from current: String?, down: Bool, in choices: [Choice<String>]) -> String? {
        let enabled = choices.filter(\.enabled).map(\.value)
        guard let current, let index = enabled.firstIndex(of: current) else { return down ? enabled.first : enabled.last }
        let next = index + (down ? 1 : -1)
        return enabled.indices.contains(next) ? enabled[next] : current
    }

    static func listFrame(button: CGRect, size: CGSize, gap: CGFloat, bounds: CGSize) -> CGRect {
        let width = min(size.width, bounds.width)
        let x = max(min(button.minX, bounds.width - width), 0)
        let spaceBelow = max(bounds.height - button.maxY - gap, 0)
        let spaceAbove = max(button.minY - gap, 0)
        let below = size.height <= spaceBelow || spaceBelow >= spaceAbove
        let height = min(size.height, below ? spaceBelow : spaceAbove)
        return CGRect(x: x, y: below ? button.maxY + gap : button.minY - gap - height, width: width, height: height)
    }

    var body: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        let choice = choices.first { $0.value == selected }
        let title = displayTitle ?? choice?.title ?? selected
        let spoken = detailed ? [choice?.code, title, choice?.detail].compactMap(\.self).joined(separator: " ") : title
        MenuButton(
            labelID: titleID, value: spoken, identifier: identifier, choices: choices, selected: selected, canOpen: canOpen, pick: pick
        ) { open in
            HStack(spacing: theme.spacing(2)) {
                if let dot = choice?.dot { Dot(style: dot) }
                if let icon = choice?.leadingIcon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                if detailed, let code = choice?.code { ChoiceCode(code: code, theme: theme) }
                Text(title)
                    .font(Font(choice?.font ?? theme.font(.body)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .rokanTooltip(title, when: .truncated)
                    .frame(maxWidth: fills ? .infinity : nil, alignment: .leading)
                if detailed, let detail = choice?.detail {
                    Text(detail).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).lineLimit(1)
                        .rokanTooltip(detail, when: .truncated)
                }
                Image(icon: .caretDown).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                    .foregroundStyle(theme.color(.textSecondary))
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h32))
            .background(shape.fill(theme.color(hovering || open ? .panelRaised : .field)))
            .overlay(shape.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
            .contentShape(shape)
            .animation(motion.hover, value: hovering)
        }
        .onHover { hovering = $0 }
    }
}

private struct ChoiceCode: View {
    let code: String
    let theme: Theme

    var body: some View {
        Text(code).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textEmphasis)).lineLimit(1)
    }
}

struct MenuButton<Label: View>: View {
    let labelID: String
    let value: String
    let identifier: String
    let choices: [Choice<String>]
    let selected: String
    var canOpen: @MainActor () -> Bool = { true }
    var panel: DropdownPanel?
    var target: String?
    let pick: @MainActor (String) -> Void
    @ViewBuilder let label: (_ open: Bool) -> Label
    @State private var opening: UUID?
    @FocusState private var focused: Bool

    var body: some View {
        Button(action: open) {
            label(opening != nil)
        }
        .buttonStyle(.plain)
        .focusable(interactions: .activate)
        .focused($focused)
        .onChange(of: target) { opening = nil }
        .onKeyPress(.return) {
            open()
            return .handled
        }
        .accessibilityLabel(L(labelID))
        .accessibilityValue(value)
        .accessibilityIdentifier(identifier)
        .anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
            guard let current = opening, canOpen() else { return nil }
            return DropdownRequest(anchor: anchor, choices: choices, selected: selected, panel: panel) { value in
                guard opening == current else { return }
                opening = nil
                guard let value else { return focused = true }
                if value != selected { pick(value) }
            } dismiss: {
                if opening == current { opening = nil }
            }
        }
    }

    private func open() {
        if canOpen() { opening = UUID() }
    }
}

private struct DropdownBackdrop: NSViewRepresentable {
    let dismiss: () -> Void

    final class Backdrop: NSView {
        var dismiss: (() -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self, name: NSWindow.didResignKeyNotification, object: nil)
            if let window {
                if let root = window.tooltipRoot { TooltipHost.inView(root)?.dismiss() }
                NotificationCenter.default.addObserver(self, selector: #selector(close), name: NSWindow.didResignKeyNotification, object: window)
            }
        }

        @objc private func close() { dismiss?() }
        override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }
        override func mouseDown(with event: NSEvent) { dismiss?() }
        override func rightMouseDown(with event: NSEvent) { dismiss?() }
    }

    func makeNSView(context: Context) -> Backdrop { Backdrop() }
    func updateNSView(_ view: Backdrop, context: Context) { view.dismiss = dismiss }
}

struct DropdownSurface: ViewModifier {
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusDialog))
        content
            .background(shape.fill(theme.color(.panelRaised)))
            .clipShape(shape)
            .overlay(shape.strokeBorder(theme.edge(theme.elevation.floating), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
    }
}

private enum ListEnd { case top, bottom }

struct DropdownLayer: View {
    let request: DropdownRequest
    let button: CGRect
    let bounds: CGSize
    @Environment(SettingsStore.self) private var settings
    @State private var highlighted: String?
    @State private var pointer = true
    @State private var closing = false
    @State private var measured: CGSize?
    @FocusState private var focused: Bool

    private func close(_ value: String? = nil, restore: Bool = true) {
        guard !closing else { return }
        closing = true
        if !restore { request.dismiss() }
        else if let value { Task { request.close(value) } }
        else { request.close(nil) }
    }

    var body: some View {
        let theme = settings.theme
        ZStack(alignment: .topLeading) {
            DropdownBackdrop { close(restore: request.menu == nil) }.accessibilityHidden(true)
            Group {
                if let menu = request.menu {
                    ActionMenuLayer(title: menu.title, entries: menu.entries, button: button, bounds: bounds, closing: $closing,
                                    cancel: { close() }) {
                        close(restore: false)
                    }
                    .elevated(theme.elevation.floating, theme: theme)
                } else if let popover = request.popover {
                    let gap = theme.spacing(0)
                    let frame = Dropdown.listFrame(button: button, size: measured ?? .zero, gap: gap, bounds: bounds)
                    popover().environment(\.popoverRoom, max(bounds.height - button.maxY, button.minY) - gap)
                        .fixedSize().onGeometryChange(for: CGSize.self) { $0.size } action: { measured = $0 }
                        .frame(width: frame.width, height: frame.height)
                        .clipShape(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel)))
                        .floating(radius: CGFloat(theme.metrics.radiusPanel))
                        .background { Color.clear.focusable(interactions: .edit).focused($focused).focusEffectDisabled() }
                        .onAppear { if !request.hasField { focused = true } }
                        .onExitCommand { close(restore: false) }
                        .modifier(PopupSurface(button: button, frame: frame))
                        .offset(x: frame.minX, y: frame.minY)
                } else {
                    dropdown.elevated(theme.elevation.floating, theme: theme)
                }
            }
        }
        .onDisappear { closing = true }
        .frame(width: bounds.width, height: bounds.height, alignment: .topLeading)
    }

    private var dropdown: some View {
        let theme = settings.theme
        let rowHeight = CGFloat(theme.metrics.h28)
        let inset = theme.spacing(0)
        let font = theme.font(.body)
        let small = theme.font(.small)
        let widest = request.choices.map { choice in
            (choice.title as NSString).size(withAttributes: [.font: choice.font ?? font]).width
                + (choice.leadingIcon == nil ? 0 : theme.spacing(6))
                + (choice.icon == nil ? 0 : theme.spacing(6))
                + (choice.badge == nil ? 0 : theme.spacing(6))
                + (choice.dot == nil ? 0 : 2 * theme.spacing(2))
                + (choice.code == nil ? 0 : CGFloat(theme.metrics.h48) + theme.spacing(2))
                + (choice.detail.map { ($0 as NSString).size(withAttributes: [.font: small]).width + theme.spacing(3) } ?? 0)
        }.max() ?? 0
        let content = CGFloat(request.choices.lines) * rowHeight + 2 * inset
        let fitted = (widest + CGFloat(theme.metrics.icon) + 3 * theme.spacing(2) + 2 * inset).rounded(.up)
        let frame = Dropdown.listFrame(
            button: button,
            size: request.panel == nil ? CGSize(width: max(button.width, fitted), height: min(content, rowHeight * 12)) : measured ?? .zero,
            gap: theme.spacing(0), bounds: bounds
        )
        return Group {
            if let panel = request.panel {
                panel.content(Binding { highlighted } set: { highlighted = $0; pointer = true }) { close($0) }
                    .fixedSize()
                    .onGeometryChange(for: CGSize.self) { $0.size } action: { measured = $0 }
                    .opacity(measured == nil ? 0 : 1)
            } else {
                list(frame: frame, content: content, inset: inset)
            }
        }
        .focusable(interactions: .edit)
        .focused($focused)
        .focusEffectDisabled()
        .onMoveCommand { direction in
            guard !closing else { return }
            switch direction {
            case .down: highlighted = Dropdown.step(from: highlighted, down: true, in: request.choices)
            case .up: highlighted = Dropdown.step(from: highlighted, down: false, in: request.choices)
            case .right where request.panel != nil: highlighted = Dropdown.step(from: highlighted, down: true, in: request.choices)
            case .left where request.panel != nil: highlighted = Dropdown.step(from: highlighted, down: false, in: request.choices)
            default: break
            }
            pointer = false
        }
        .onKeyPress(.return) {
            close(highlighted)
            return .handled
        }
        .onExitCommand { close() }
        .onChange(of: focused) { held, holds in
            if held && !holds { close(restore: false) }
        }
        .environment(\.menuPointer, pointer)
        .modifier(PopupSurface(button: button, frame: frame))
        .offset(x: frame.minX, y: frame.minY)
        .onAppear {
            focused = true
            pointer = MenuPointer.opened
        }
    }

    private func list(frame: CGRect, content: CGFloat, inset: CGFloat) -> some View {
        let scrolls = frame.height < content
        let firstAction = request.choices.first { $0.actionIcon != nil }?.value
        return ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    Color.clear.frame(height: inset).id(ListEnd.top)
                    ForEach(request.choices.indexed, id: \.element.value) { index, choice in
                        if let heading = request.choices.heading(before: index) { self.heading(heading, first: index == 0) }
                        row(choice)
                            .overlay(alignment: .top) {
                                if choice.value == firstAction, choice.value != request.choices.first?.value {
                                    Divider()
                                }
                            }.id(choice.value)
                    }
                    Color.clear.frame(height: inset).id(ListEnd.bottom)
                }
                .padding(.horizontal, inset)
                .overlayScrollers(fade: .panelRaised)
            }
            .scrollIndicators(scrolls ? .automatic : .never)
            .onChange(of: highlighted) { old, value in
                if let value { reveal(value, from: old, proxy) }
            }
            .onAppear {
                highlighted = request.choices.first { $0.value == request.selected && $0.enabled }?.value
                if let highlighted { proxy.scrollTo(highlighted, anchor: .center) }
            }
        }
        .frame(width: frame.width, height: frame.height)
        .modifier(DropdownSurface())
    }

    private func heading(_ title: String, first: Bool) -> some View {
        let theme = settings.theme
        return Text(title).groupLabel(theme).lineLimit(1)
            .rokanTooltip(title, when: .truncated)
            .padding(.horizontal, theme.spacing(2))
            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h28), maxHeight: CGFloat(theme.metrics.h28), alignment: .leading)
            .overlay(alignment: .top) { if !first { Divider() } }
            .accessibilityAddTraits(.isHeader)
    }

    private func reveal(_ value: String, from old: String?, _ proxy: ScrollViewProxy) {
        let values = request.choices.map(\.value)
        guard !pointer, let index = values.firstIndex(of: value) else { return proxy.scrollTo(value) }
        if index > old.flatMap(values.firstIndex) ?? -1 {
            index + 1 < values.count ? proxy.scrollTo(values[index + 1]) : proxy.scrollTo(ListEnd.bottom)
        } else {
            index > 0 ? proxy.scrollTo(values[index - 1]) : proxy.scrollTo(ListEnd.top)
        }
    }

    private func row(_ choice: Choice<String>) -> some View {
        let theme = settings.theme
        let isSelected = choice.value == request.selected
        return Button { close(choice.value) } label: {
            HStack(spacing: theme.spacing(2)) {
                Image(icon: choice.actionIcon ?? .check).glyph(CGFloat(theme.metrics.icon))
                    .opacity(isSelected || choice.actionIcon != nil ? 1 : 0).accessibilityHidden(true)
                if let dot = choice.dot { Dot(style: dot) }
                if let icon = choice.leadingIcon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                if let code = choice.code { ChoiceCode(code: code, theme: theme).frame(minWidth: CGFloat(theme.metrics.h48), alignment: .leading) }
                Text(choice.title)
                    .font(Font(choice.font ?? theme.font(.body)))
                    .lineLimit(1)
                    .rokanTooltip(choice.title, when: .truncated)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let icon = choice.icon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall))
                        .foregroundStyle(theme.color(.statusAlert)).accessibilityHidden(true)
                }
                if let badge = choice.badge { CountBadge(count: badge) }
                if let detail = choice.detail {
                    Text(detail)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .lineLimit(1)
                        .rokanTooltip(detail, when: .truncated)
                        .padding(.leading, theme.spacing(1))
                }
            }
            .foregroundStyle(theme.color(choice.enabled ? .textEmphasis : .textTertiary))
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h28))
            .background(MenuHighlight(active: highlighted == choice.value))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!choice.enabled)
        .onHover { inside in
            if inside, choice.enabled {
                highlighted = choice.value
                pointer = true
            }
        }
        .accessibilityValue(choice.spoken ?? "")
        .accessibilityIdentifier(choice.identifier)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}
