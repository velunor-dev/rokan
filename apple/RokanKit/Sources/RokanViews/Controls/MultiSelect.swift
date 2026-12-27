// A field that holds the chosen items as chips and opens a menu to check several of them in a row. The button lies behind
// the chips, so everything but their remove buttons lets the click through to it. Names often differ only at their end, so
// the menu cuts them in the middle.
import RokanKit
import SwiftUI

struct MultiSelect: View {
    let label: String
    let placeholder: String
    let choices: [Choice<String>]
    let chosen: Set<String>
    let identifier: String
    var hint = ""
    let set: @MainActor (_ value: String, _ on: Bool) -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let shape = RoundedRectangle(cornerRadius: CGFloat(metrics.radius))
        let picked = choices.filter { chosen.contains($0.value) }
        HStack(spacing: theme.spacing(1)) {
            if picked.isEmpty {
                Text(placeholder).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textTertiary)).lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.leading, theme.spacing(0))
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
            } else {
                Flow(spacing: theme.spacing(0)) {
                    ForEach(picked, id: \.value) { choice in
                        RemovableChip(title: choice.title, identifier: "\(choice.identifier)-chip") { set(choice.value, false) }
                    }
                }
            }
            Image(icon: .caretDown).glyph(CGFloat(metrics.iconSmall)).foregroundStyle(theme.color(.textSecondary))
                .allowsHitTesting(false).accessibilityHidden(true)
        }
        .padding(.leading, theme.spacing(0)).padding(.trailing, theme.spacing(1)).padding(.vertical, theme.spacing(0))
        .frame(minHeight: CGFloat(metrics.h32))
        .background {
            RokanMenu(title: label) {
                for choice in choices {
                    let on = chosen.contains(choice.value)
                    MenuEntry.choice(title: choice.title, checked: on, identifier: choice.identifier, keepsOpen: true,
                                     cutsMiddle: true) { set(choice.value, !on) }
                }
            } label: {
                shape.fill(theme.color(.field))
                    .overlay(shape.strokeBorder(theme.color(.separator), lineWidth: CGFloat(metrics.separator) / displayScale))
            }
            .accessibilityLabel(label)
            .accessibilityValue(picked.map(\.title).joined(separator: ", "))
            .accessibilityHint(hint)
            .accessibilityIdentifier(identifier)
        }
    }
}
