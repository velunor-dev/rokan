// One keyboard focus stop with arrow navigation. The native radio group exposes the selected choice
// and each individual identifier to VoiceOver, with the count beside a title as part of its name.
import RokanKit
import SwiftUI

struct SegControl<Value: Hashable>: View {
    let labelID: String
    let choices: [Choice<Value>]
    let selected: Value
    var size: ControlSize = .regular
    let pick: @MainActor (Value) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let inset = CGFloat(theme.metrics.accentLine)
        HStack(spacing: inset) {
            ForEach(choices, id: \.value) { choice in
                TabChoice(choice: choice, selected: choice.value == selected, segment: size) { pick(choice.value) }
            }
        }
        .slidingSelection(selected)
        .padding(inset)
        .background(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)).fill(theme.color(.hairline)))
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            if let value = choices.filter(\.enabled).map(\.value).neighbour(of: selected, moving: direction) { pick(value) }
        }
        .accessibilityRepresentation {
            Picker(L(labelID), selection: Binding(get: { selected }, set: { pick($0) })) {
                ForEach(choices, id: \.value) { choice in
                    Text([choice.title, choice.detail].compactMap(\.self).joined(separator: " ")).tag(choice.value).selectionDisabled(!choice.enabled)
                        .accessibilityIdentifier(choice.identifier)
                        .accessibilityHint(choice.help ?? "")
                }
            }
            .pickerStyle(.radioGroup)
            .horizontalRadioGroupLayout()
            .labelsHidden()
        }
    }
}
