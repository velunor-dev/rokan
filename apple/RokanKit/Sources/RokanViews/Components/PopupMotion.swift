// The host tracks insertion and removal. Each surface knows its final placement, including flips
// and edge clamping. Keep the field and menu rows mounted and focusable throughout insertion.
// A menu row the pointer highlights takes the row hover colour; one the keyboard moved to, or the current choice when
// the menu opened from the keyboard, takes the navigation selection colour. Each menu records which input last moved
// its highlight rather than comparing rows, so the pointer coming back to the row the keyboard chose lights it softly.
// A scrim, under a sheet or the global search, takes the theme's strength and fades with the surface timings.
import AppKit
import RokanKit
import SwiftUI

extension EnvironmentValues {
    @Entry var popupPhase = TransitionPhase.identity
    @Entry var menuPointer = true
    @Entry var quietFocus = false
}

@MainActor enum MenuPointer {
    static var opened: Bool {
        guard let event = NSApp.currentEvent else { return false }
        return ![.keyDown, .keyUp].contains(event.type)
    }

    static var keyed: Bool { NSApp.currentEvent.map { [.keyDown, .keyUp].contains($0.type) } ?? false }

    static func fill(pointer: Bool) -> ThemeColorName { pointer ? .hoverRow : .selectionNav }
}

private struct PopupTransition: Transition {
    func body(content: Content, phase: TransitionPhase) -> some View {
        let leaving = phase == .didDisappear
        content
            .environment(\.popupPhase, phase)
            .allowsHitTesting(!leaving)
            .disabled(leaving)
            .accessibilityHidden(leaving)
    }
}

struct PopupHost<Content: View>: View {
    let presented: Bool
    @ViewBuilder let content: () -> Content
    @State private var generation = 0
    @ControlMotion private var motion

    var body: some View {
        let tokens = motion.tokens
        ZStack(alignment: .topLeading) {
            if presented {
                content().id(generation).transition(PopupTransition())
            }
        }
        .onChange(of: presented) { if !presented { generation += 1 } }
        .trackingTransition(presented)
        .animation(presented ? motion.fadeIn(tokens.appearTransform) : motion.exit(tokens.disappear), value: presented)
    }
}

struct PopupSurface: ViewModifier {
    let button: CGRect
    let frame: CGRect
    var palette = false
    @State private var placed = false
    @Environment(\.popupPhase) private var phase
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        let tokens = motion.tokens
        let above = frame.minY < button.minY
        let anchor = UnitPoint(x: frame.width > 0 ? min(1, max(0, (button.midX - frame.minX) / frame.width)) : 0,
                               y: above ? 1 : 0)
        let leaving = phase == .didDisappear
        let shown = placed && !leaving
        let transformed = motion.enabled && !shown
        let scale = palette || leaving ? motion.retreatScale : tokens.appearScale
        let offset = (above ? tokens.offset : -tokens.offset) / (leaving ? 2 : 1)
        content
            .animation(leaving ? motion.exit(tokens.disappear) : motion.enter(tokens.appearTransform)) {
                $0.scaleEffect(transformed ? scale : 1, anchor: anchor)
                    .offset(y: transformed ? offset : 0)
            }
            .animation(leaving ? motion.exit(tokens.disappear) : motion.fadeIn(tokens.appearOpacity)) {
                $0.opacity(shown ? 1 : 0)
            }
            .trackingTransition(shown)
            .onChange(of: frame.width > 0, initial: true) { _, ready in
                if ready { placed = true }
            }
    }
}

struct MenuHighlight: View {
    let active: Bool
    var fill: ThemeColorName?
    @Environment(\.menuPointer) private var pointer
    @Environment(SettingsStore.self) private var settings
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
            .fill(active ? theme.color(fill ?? MenuPointer.fill(pointer: pointer)) : .clear)
            .animation(active ? nil : motion.enter(motion.tokens.press), value: active)
    }
}

struct Scrim: View {
    let shown: Bool
    var color = Color.black
    @Environment(SettingsStore.self) private var settings
    @ControlMotion private var motion

    var body: some View {
        ZStack {
            if shown {
                color.opacity(settings.theme.elevation.scrim).ignoresSafeArea().accessibilityHidden(true).transition(.opacity)
            }
        }
        .animation(shown ? motion.fadeIn(motion.tokens.appearOpacity) : motion.exit(motion.tokens.disappear), value: shown)
    }
}
