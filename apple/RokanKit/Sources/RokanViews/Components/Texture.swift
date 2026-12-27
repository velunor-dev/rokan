// Shared control effects. Compensate for a thicker highlight on low-density displays by reducing its opacity.
// The selected relief, its shadow geometry, the floating surfaces, dropdowns and tooltips read the theme's elevation
// tokens (`elevated`, `edge`); the primary and secondary reliefs keep their own shadow and edge strengths. An empty
// shadow layer has zero opacity and draws nothing. RaisedLayer is the selected relief for AppKit layers in
// flipped views: its highlight sits at the layer's top edge, between the corners.
// A floating panel casts its shadow from its shape alone: a shadow on the panel's content falls into the panel from every
// row that a scroll view inside it draws in a layer of its own. A panel that fills its own window leaves the shadow to
// the window: one drawn inside is cut off at the window's square corners.
// Disabled buttons retain the native plain style's dimming. Only enabled controls use press feedback.
// The editor sheet takes focus from its parent. Its visible resize follows Reduce Motion
// independently of the parent's key status. Hidden windows still skip the transition.
import RokanCore
import RokanKit
import SwiftUI

@propertyWrapper @MainActor struct ControlMotion: DynamicProperty {
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window: WindowState?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var wrappedValue: Motion {
        Motion(tokens: settings.theme.motion, policy: window?.motion ?? .hidden, reduceMotion: reduceMotion)
    }
}

struct Motion: Equatable {
    let tokens: MotionTokens
    let policy: MotionPolicy
    let reduceMotion: Bool

    var enabled: Bool { policy == .focused && !reduceMotion }
    static let heightLimit = 50
    var collapseFade: Double { tokens.collapse * 0.6 }
    var retreatScale: Double { (1 + tokens.appearScale) / 2 }

    func rowDelay(_ index: Int) -> Double {
        tokens.rowDelay * Double(min(index, Int(tokens.rowDelayLimit)))
    }

    var editorResize: Animation? {
        policy == .hidden || reduceMotion ? nil : tokens.enter.animation(tokens.page)
    }

    var hover: Animation? { enter(tokens.instant) }

    func enter(_ duration: Double) -> Animation? { enabled ? tokens.enter.animation(duration) : nil }
    func move(_ duration: Double) -> Animation? { enabled ? tokens.moveCurve.animation(duration) : nil }
    func exit(_ duration: Double) -> Animation? { enabled ? tokens.exit.animation(duration) : nil }

    func fadeIn(_ duration: Double) -> Animation? {
        guard policy == .focused else { return nil }
        return tokens.enter.animation(reduceMotion ? min(duration, tokens.reducedFade) : duration)
    }

    func press(_ pressed: Bool) -> Animation? { enter(pressed ? tokens.press : tokens.release) }

    var slide: Animation? {
        enabled ? .spring(response: tokens.slideResponse, dampingFraction: tokens.slideDampingFraction) : nil
    }
}

extension MotionCurve {
    fileprivate func animation(_ duration: Double) -> Animation {
        .timingCurve(x1, y1, x2, y2, duration: duration)
    }

    var timingFunction: CAMediaTimingFunction {
        CAMediaTimingFunction(controlPoints: Float(x1), Float(y1), Float(x2), Float(y2))
    }

    var unitCurve: UnitCurve {
        .bezier(startControlPoint: UnitPoint(x: x1, y: y1), endControlPoint: UnitPoint(x: x2, y: y2))
    }
}

struct PressStyle: PrimitiveButtonStyle {
    var icon = false
    @Environment(\.isEnabled) private var enabled

    func makeBody(configuration: Configuration) -> some View {
        if enabled {
            Button(configuration).buttonStyle(Feedback(icon: icon))
        } else {
            Button(configuration).buttonStyle(.plain)
        }
    }

    private struct Feedback: ButtonStyle {
        let icon: Bool
        @ControlMotion private var motion

        func makeBody(configuration: Configuration) -> some View {
            configuration.label.pressFeedback(configuration.isPressed, motion: motion, icon: icon)
        }
    }
}

enum Relief {
    case primary, secondary, selected
}

extension Theme {
    func edge(_ elevation: Elevation) -> Color {
        Color(nsColor: nsColor(.separator).withAlphaComponent(elevation.edge))
    }
}

extension View {
    func pressFeedback(_ pressed: Bool, motion: Motion, icon: Bool = false) -> some View {
        let scale = icon ? motion.tokens.iconPressScale : motion.tokens.pressScale
        return animation(motion.press(pressed)) { view in
            view.scaleEffect(pressed && motion.enabled ? scale : 1)
        }
    }

    func raised(_ relief: Relief, radius: CGFloat? = nil) -> some View {
        modifier(Raised(relief: relief, radius: radius))
    }

    func floating(radius: CGFloat? = nil, shadow: Bool = true) -> some View {
        modifier(Floating(radius: radius, shadow: shadow))
    }

    func elevated(_ elevation: Elevation, theme: Theme) -> some View {
        let (unit, ink) = (CGFloat(theme.metrics.scale), theme.color(.terminal))
        let (contact, ambient) = (elevation.contact, elevation.ambient)
        return shadow(color: ink.opacity(contact.opacity), radius: CGFloat(contact.blur) * unit, y: CGFloat(contact.y) * unit)
            .shadow(color: ink.opacity(ambient.opacity), radius: CGFloat(ambient.blur) * unit, y: CGFloat(ambient.y) * unit)
    }

    func focusRing(_ focused: Bool, theme: Theme, radius: CGFloat) -> some View {
        overlay { FocusRing(focused: focused, theme: theme, radius: radius) }
    }
}

private struct FocusRing: View {
    let focused: Bool
    let theme: Theme
    let radius: CGFloat
    #if canImport(RokanMock)
    @Environment(\.forcedState) private var forcedState
    #endif

    var body: some View {
        let visible = focused && FocusVisible.shared.shown
        #if canImport(RokanMock)
        let show = forcedState.map { $0 == .focused } ?? visible
        #else
        let show = visible
        #endif
        if show {
            let line = CGFloat(theme.metrics.accentLine)
            RoundedRectangle(cornerRadius: radius + line)
                .strokeBorder(theme.color(.statusInfo), lineWidth: line)
                .padding(-2 * line)
                .allowsHitTesting(false)
        }
    }
}

private struct Raised: ViewModifier {
    let relief: Relief
    let radius: CGFloat?
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: radius ?? CGFloat(theme.metrics.radius))
        let point = CGFloat(theme.metrics.separator)
        let highlight = max(point / 2, point / displayScale)
        let light = theme.nsColor(.separator)
        let raised = theme.elevation.raised
        let alpha = relief == .primary ? 0.65 : relief == .selected ? raised.edge : light.alphaComponent
        let dark = theme.color(.terminal)
        let opacity = relief == .primary ? 0.28 : relief == .selected ? raised.contact.opacity : 0.22
        let unit = CGFloat(theme.metrics.scale)
        content
            .overlay(alignment: .top) {
                Color(nsColor: light.withAlphaComponent(alpha * point / (2 * highlight)))
                    .frame(height: highlight)
            }
            .clipShape(shape)
            .background {
                if relief != .selected {
                    shape.stroke(dark.opacity(relief == .primary ? 0.60 : 0.75), lineWidth: point)
                }
            }
            .shadow(color: dark.opacity(opacity), radius: CGFloat(raised.contact.blur) * unit, y: CGFloat(raised.contact.y) * unit)
    }
}

final class RaisedLayer: CALayer {
    private let highlight = CALayer()

    override var bounds: CGRect {
        didSet { placeHighlight() }
    }

    func style(_ fill: NSColor, radius: CGFloat, theme: Theme, displayScale: CGFloat) {
        let raised = theme.elevation.raised
        let unit = CGFloat(theme.metrics.scale)
        let point = CGFloat(theme.metrics.separator)
        let line = max(point / 2, point / displayScale)
        backgroundColor = fill.cgColor
        cornerRadius = radius
        shadowColor = theme.nsColor(.terminal).cgColor
        shadowOpacity = Float(raised.contact.opacity)
        shadowRadius = CGFloat(raised.contact.blur) * unit
        shadowOffset = CGSize(width: 0, height: CGFloat(raised.contact.y) * unit)
        highlight.actions = ["bounds": NSNull(), "position": NSNull()]
        highlight.backgroundColor = theme.nsColor(.separator).withAlphaComponent(raised.edge * point / (2 * line)).cgColor
        highlight.frame.size.height = line
        if highlight.superlayer == nil { addSublayer(highlight) }
        placeHighlight()
    }

    private func placeHighlight() {
        highlight.frame = CGRect(x: cornerRadius, y: 0, width: max(0, bounds.width - 2 * cornerRadius), height: highlight.frame.height)
    }
}


private struct Floating: ViewModifier {
    let radius: CGFloat?
    let shadow: Bool
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: radius ?? CGFloat(theme.metrics.radiusDialog))
        let line = CGFloat(theme.metrics.separator)
        let floating = theme.elevation.floating
        content
            .overlay(shape.strokeBorder(theme.edge(floating), lineWidth: line))
            .background(shape.fill(theme.color(.panelRaised)))
            .background {
                if shadow {
                    shape.stroke(theme.color(.terminal).opacity(0.85), lineWidth: line)
                        .background(shape.fill(theme.color(.panelRaised)).elevated(floating, theme: theme))
                }
            }
    }
}
