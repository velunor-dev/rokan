// Native Toggle owns the binding, including mixed collections. Keep its switch or checkbox semantics
// in the accessibility representation. Switches have external labels, checkboxes include theirs.
// The plain style dims the entire disabled face before the control opacity is applied.
import RokanKit
import SwiftUI

struct SavingToggle: View {
    let title: String
    let on: Bool
    let save: @MainActor (Bool) async -> Void
    @State private var status = PickStatus()

    var body: some View {
        Toggle(title, isOn: Binding(get: { status.value(on) }, set: { value in
            status.run(pending: value) { await save(value) }
        }))
    }
}

struct RokanToggle: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        ToggleBody(configuration: configuration, checkbox: false)
    }
}

struct RokanCheckbox: ToggleStyle {
    func makeBody(configuration: Configuration) -> some View {
        ToggleBody(configuration: configuration, checkbox: true)
    }
}

private struct ToggleBody: View {
    let configuration: ToggleStyleConfiguration
    let checkbox: Bool
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        let button = Button {
            configuration.isOn = configuration.isMixed || !configuration.isOn
        } label: {
            ToggleFace(checkbox: checkbox, on: configuration.isOn, mixed: configuration.isMixed, label: configuration.label)
        }
        Group {
            if enabled {
                button.buttonStyle(TogglePress())
            } else {
                button.buttonStyle(.plain)
            }
        }
        .opacity(enabled ? 1 : Double(settings.theme.metrics.disabledOpacity))
        .accessibilityRepresentation {
            if checkbox {
                Toggle(configuration).toggleStyle(.checkbox)
            } else {
                Toggle(configuration).toggleStyle(.switch)
            }
        }
    }
}

private extension EnvironmentValues {
    @Entry var switchPressed = false
}

private struct TogglePress: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.environment(\.switchPressed, configuration.isPressed)
    }
}

private struct ToggleFace: View {
    let checkbox: Bool
    let on: Bool
    let mixed: Bool
    let label: ToggleStyleConfiguration.Label
    @Environment(\.switchPressed) private var pressed
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isFocused) private var focused
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let side = theme.spacing(3)
        return HStack(spacing: theme.spacing(1)) {
            Group {
                if checkbox {
                    let checked = mixed || on
                    let radius = CGFloat(theme.metrics.radiusMark)
                    let shape = RoundedRectangle(cornerRadius: radius)
                    shape.fill(theme.color(checked ? .buttonPrimary : .field))
                        .frame(width: side, height: side)
                        .overlay {
                            if checked {
                                Image(icon: mixed ? .minus : .check)
                                    .glyph(theme.spacing(2))
                                    .accessibilityHidden(true)
                                    .foregroundStyle(theme.color(.background))
                            } else {
                                shape.strokeBorder(
                                    Color(nsColor: theme.nsColor(.border).withAlphaComponent(0.22)),
                                    lineWidth: CGFloat(theme.metrics.separator)
                                )
                            }
                        }
                        .focusRing(focused, theme: theme, radius: radius)
                        .animation(motion.hover, value: on)
                } else {
                    let track = Color(nsColor: theme.nsColor(.track).withAlphaComponent(0.16))
                    let inset = CGFloat(theme.metrics.accentLine)
                    let diameter = theme.spacing(2)
                    let stretch = pressed && motion.enabled ? motion.tokens.switchStretch * CGFloat(theme.metrics.scale) : 0
                    Capsule().fill(on ? theme.color(.buttonPrimary) : track)
                        .frame(width: side + diameter, height: side)
                        .overlay(Capsule().strokeBorder(theme.color(.terminal).opacity(0.4), lineWidth: CGFloat(theme.metrics.separator) / 2))
                        .animation(motion.hover, value: on)
                        .overlay(alignment: .leading) {
                            Capsule(style: .circular).fill(theme.color(on ? .background : .text))
                                .animation(motion.hover, value: on)
                                .frame(width: diameter + stretch, height: diameter)
                                .shadow(color: theme.color(.terminal).opacity(0.35), radius: CGFloat(theme.metrics.radiusBar), y: CGFloat(theme.metrics.separator))
                                .padding(inset)
                                .offset(x: on ? -stretch : 0)
                                .animation(motion.press(pressed), value: pressed)
                                .animation(motion.enter(motion.tokens.switchSlide)) { knob in
                                    knob.offset(x: on ? side - 2 * inset : 0)
                                }
                        }
                        .focusRing(focused, theme: theme, radius: side / 2)
                }
            }
            .frame(width: CGFloat(checkbox ? theme.metrics.h24 : theme.metrics.h32), height: CGFloat(theme.metrics.h24))
            if checkbox {
                label
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
            }
        }
        .contentShape(Rectangle())
    }
}
