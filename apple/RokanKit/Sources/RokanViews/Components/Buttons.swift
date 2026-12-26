// ButtonFace also styles a menu's label while the menu owns the button and its pressed state.
import RokanCore
import RokanKit
import SwiftUI

enum ControlSize {
    case regular, compact

    func height(_ metrics: Metrics) -> CGFloat {
        CGFloat(self == .compact ? metrics.h24 : metrics.h32)
    }
}

enum ButtonState {
    case normal, hover, pressed, disabled
    #if canImport(RokanMock)
    case focused
    #endif
}

enum ButtonKind {
    case primary, secondary, text, danger

    func colors(_ state: ButtonState) -> (fill: ThemeColorName?, text: ThemeColorName) {
        switch self {
        case .primary:
            return (state == .pressed ? .textSelected : state == .hover ? .textEmphasis : .buttonPrimary, .background)
        case .secondary, .danger:
            let fill: ThemeColorName = state == .pressed ? .panelRaised : state == .hover ? .hoverButton : .control
            return (fill, self == .danger ? .textAlert : .textEmphasis)
        case .text:
            return state == .hover || state == .pressed ? (.hoverRow, .textEmphasis) : (nil, .textSecondary)
        }
    }
}

struct RokanButtonStyle: ButtonStyle {
    let kind: ButtonKind
    var size: ControlSize = .regular
    var on = false

    @ControlMotion private var motion

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .modifier(ButtonFace(kind: kind, size: size, on: on, pressed: configuration.isPressed))
            .pressFeedback(configuration.isPressed, motion: motion)
    }
}

struct ButtonFace: ViewModifier {
    let kind: ButtonKind
    var size: ControlSize = .regular
    var on = false
    let pressed: Bool
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled
    @Environment(\.isFocused) private var focused
    @Environment(\.quietFocus) private var quietFocus
    #if canImport(RokanMock)
    @Environment(\.forcedState) private var forcedState
    #endif
    @State private var hovering = false
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        let theme = settings.theme
        let live: ButtonState = !enabled ? .disabled : pressed ? .pressed : hovering ? .hover : .normal
        #if canImport(RokanMock)
        let state = forcedState ?? live
        #else
        let state = live
        #endif
        let colors = kind.colors(state)
        let radius = CGFloat(theme.metrics.radius)
        let shape = RoundedRectangle(cornerRadius: radius)
        content
            .font(Font(theme.font(size == .compact ? .small : .body)))
            .imageScale(size == .compact ? .small : .medium)
            .fontWeight(kind == .primary ? .semibold : .medium)
            .foregroundStyle(theme.color(colors.text))
            .lineLimit(1)
            .padding(.horizontal, theme.spacing(size == .compact ? 1 : 2))
            .frame(height: size.height(theme.metrics))
            .background {
                if let fill = colors.fill {
                    let base = shape.fill(theme.color(on && state != .pressed ? .selectionSegment : fill))
                    if kind == .text || state == .pressed {
                        base
                    } else {
                        base.raised(on ? .selected : kind == .primary ? .primary : .secondary)
                    }
                }
            }
            .contentShape(shape)
            .focusRing(focused && !quietFocus, theme: theme, radius: radius)
            .opacity(state == .disabled ? Double(theme.metrics.disabledOpacity) : 1)
            .onHover { hovering = $0 }
            .animation(motion.hover, value: hovering)
            .animation(motion.hover, value: pressed)
    }
}
