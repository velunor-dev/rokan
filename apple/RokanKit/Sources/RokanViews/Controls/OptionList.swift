// Options that each need a line of explanation: one focus stop with arrow navigation over those that can be chosen.
// The native radio group speaks for them; the line below an option is its hint, also when it says why it is disabled.
// That line has to stay readable, so a disabled option only ignores the pointer: disabled() would dim it as well.
import RokanKit
import SwiftUI

struct OptionList<Value: Hashable>: View {
    let labelID: String
    let choices: [Choice<Value>]
    let selected: Value
    let pick: @MainActor (Value) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let inset = CGFloat(theme.metrics.accentLine)
        VStack(spacing: inset) {
            ForEach(choices, id: \.value) { choice in
                Option(choice: choice, selected: choice.value == selected) { pick(choice.value) }
            }
        }
        .slidingSelection(selected)
        .padding(inset)
        .background(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)).fill(theme.color(.hairline)))
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            if let value = choices.filter(\.enabled).map(\.value).neighbour(of: selected, moving: direction, vertical: true) { pick(value) }
        }
        .accessibilityRepresentation {
            Picker(L(labelID), selection: Binding(get: { selected }, set: { pick($0) })) {
                ForEach(choices, id: \.value) { choice in
                    Text(choice.title).tag(choice.value).selectionDisabled(!choice.enabled)
                        .accessibilityIdentifier(choice.identifier)
                        .accessibilityHint(choice.detail ?? "")
                }
            }
            .pickerStyle(.radioGroup)
            .labelsHidden()
        }
    }
}

private struct Option<Value: Hashable>: View {
    let choice: Choice<Value>
    let selected: Bool
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.selectionLabelAnimation) private var labelAnimation
    @ControlMotion private var motion
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radiusMark)
        let shape = RoundedRectangle(cornerRadius: radius)
        Button(action: action) {
            VStack(alignment: .leading, spacing: 0) {
                Text(choice.title)
                    .font(Font(theme.font(.body, weight: selected ? .semibold : .regular)))
                    .foregroundStyle(theme.color(!choice.enabled ? .textDisabled : selected ? .textEmphasis : .textSecondary))
                if let detail = choice.detail {
                    Text(detail)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(selected ? .textSelected : .textTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .multilineTextAlignment(.leading)
            .animation(labelAnimation, value: selected)
            .padding(.horizontal, theme.spacing(2))
            .padding(.vertical, theme.spacing(0))
            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h44), alignment: .leading)
            .background {
                if selected {
                    shape.fill(theme.color(.selectionSegment)).raised(.selected, radius: radius).selectionShape()
                } else if hovering && choice.enabled {
                    shape.fill(theme.color(.hoverRow))
                }
            }
            .contentShape(shape)
        }
        .buttonStyle(PressStyle())
        .focusable(false)
        .allowsHitTesting(choice.enabled)
        .onHover { hovering = $0 }
        .animation(motion.hover, value: hovering)
    }
}
