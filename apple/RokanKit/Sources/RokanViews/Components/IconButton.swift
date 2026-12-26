// Inline callers can reserve only the glyph width while retaining a full compact hit target.
// An action that copies shows a check mark for a moment instead of the window's message; see Toast.swift.
// A nil binding denotes a panel that is absent on this page. It keeps its toolbar position.
import RokanCore
import RokanKit
import SwiftUI

enum IconButtonSize {
    case toolbar, inline

    func side(_ metrics: Metrics) -> CGFloat {
        CGFloat(self == .toolbar ? metrics.h32 : metrics.h24)
    }
}

struct IconButton: View {
    let symbol: Icon
    let label: String
    var size: IconButtonSize = .toolbar
    var badge = false
    var help: String?
    var animateIcon = false
    let action: @MainActor () -> Void
    var color = ThemeColorName.icon
    var boxed = true
    var identifier = ""
    var selected = false
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled
    @Environment(\.isFocused) private var focused
    #if canImport(RokanMock)
    @Environment(\.forcedState) private var forcedState
    #endif
    @Environment(\.clock) private var clock
    @State private var hovering = false
    @State private var mark: CopyMark?
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let copied = mark?.id != nil
        let glyph = CGFloat(size == .toolbar && symbol != .x ? metrics.icon : metrics.iconSmall)
        let side = size.side(metrics)
        let radius = CGFloat(size == .toolbar ? metrics.radius : metrics.radiusMark)
        #if canImport(RokanMock)
        let hot = forcedState.map { $0 == .hover } ?? (enabled && hovering)
        #else
        let hot = enabled && hovering
        #endif
        let tint: ThemeColorName = !enabled ? .textDisabled : copied ? .statusOk : selected || hot ? .textEmphasis : color
        Button(action: run) {
            Image(icon: copied ? .check : symbol).glyph(glyph)
                .foregroundStyle(theme.color(tint))
                .hoverAct(animateIcon && !copied ? symbol : nil, size: glyph, color: tint, hovering: hovering, motion: motion)
                .frame(width: side, height: side)
                .contentShape(Rectangle())
        }
        .buttonStyle(PressStyle(icon: true))
        .background(selected ? theme.color(.selectionNav) : hot ? theme.color(.hoverRow) : .clear, in: RoundedRectangle(cornerRadius: radius))
        .overlay(alignment: .topTrailing) {
            if badge {
                let dot = CGFloat(metrics.radius)
                Circle().fill(theme.color(.statusAlert))
                    .frame(width: dot, height: dot)
                    .background(Circle().fill(theme.color(.toolbar)).padding(-CGFloat(metrics.accentLine)))
                    .padding(dot)
                    .allowsHitTesting(false)
            }
        }
        .focusRing(focused, theme: theme, radius: radius)
        .frame(width: boxed ? side : glyph, height: boxed ? side : glyph)
        .onHover { hovering = $0 }
        .animation(motion.hover, value: hot)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityLabel(label)
        .accessibilityValue(copied ? L("ui-ai-copied") : "")
        .accessibilityIdentifier(identifier)
        .rokanTooltip(help ?? label)
    }

    private func run() {
        let mark = mark ?? CopyMark()
        self.mark = mark
        mark.run(identifier, clock: clock, action)
    }
}

extension IconButton {
    init(
        icon: Icon = .x, color: ThemeColorName = .textTertiary, boxed: Bool = false, animateIcon: Bool = false,
        labelID: String, label: String? = nil, identifier: String, action: @escaping @MainActor () -> Void
    ) {
        self.init(symbol: icon, label: label ?? L(labelID), size: .inline, animateIcon: animateIcon, action: action, color: color, boxed: boxed, identifier: identifier)
    }
}

enum PanelEdge {
    case left, bottom, right

    @MainActor func accessibilityLabel(isOpen: Bool?) -> String {
        let edge: String = switch self {
        case .left: L("ui-panel-left")
        case .bottom: L("ui-panel-bottom")
        case .right: L("ui-panel-right")
        }
        let id = isOpen.map { $0 ? "ui-panel-expanded" : "ui-panel-collapsed" } ?? "ui-panel-unavailable"
        return L(id, ["edge": edge])
    }
}

struct PanelToggle: View {
    let edge: PanelEdge
    let isOpen: Binding<Bool>?
    let label: String
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let open = isOpen?.wrappedValue
        let name = edge.accessibilityLabel(isOpen: open)
        let side = CGFloat(theme.metrics.h32)
        let glyph = CGFloat(theme.metrics.icon)
        let color: ThemeColorName = open == nil || !enabled ? .textDisabled : open == true ? .textEmphasis : .textSecondary
        Button {
            isOpen?.wrappedValue.toggle()
        } label: {
            Group {
                if open == true || edge == .bottom {
                    let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusBar))
                    let line = CGFloat(theme.metrics.separator)
                    let bottom = edge == .bottom
                    shape.strokeBorder(lineWidth: line)
                        .overlay(alignment: bottom ? .bottom : edge == .left ? .leading : .trailing) {
                            Rectangle()
                                .frame(width: bottom ? nil : glyph / 3, height: bottom ? (open == true ? glyph / 3 : line) : nil)
                                .offset(y: open == true ? 0 : -glyph / 3)
                        }
                        .clipShape(shape)
                        .frame(width: glyph, height: glyph - 2 * line)
                } else {
                    Image(icon: edge == .left ? .sidebar : .sidebarMirror).glyph(glyph)
                }
            }
            .foregroundStyle(theme.color(color))
            .frame(width: side, height: side)
            .contentShape(Rectangle())
            .trackingTransition(open)
            .animation(motion.enter(motion.tokens.instant), value: open)
        }
        .buttonStyle(PressStyle(icon: true))
        .disabled(open == nil)
        .accessibilityLabel(name)
        .accessibilityAddTraits(open == true ? .isSelected : [])
        .rokanTooltip(open == nil ? name : label)
    }
}
