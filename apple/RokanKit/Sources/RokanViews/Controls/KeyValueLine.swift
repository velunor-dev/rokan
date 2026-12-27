// Selectable detail row. Keep the full value available when truncated and combine it with its title for VoiceOver.
// A tail follows the value after a dot, in its own colour.
import RokanKit
import SwiftUI

struct KeyValueLine: View {
    let title: String
    let value: String
    var mono = false
    var marked = false
    var color = ThemeColorName.text
    let identifier: String
    var truncation: Text.TruncationMode = .middle
    var tail: (text: String, color: ThemeColorName)?
    @Environment(SettingsStore.self) private var settings
    @Environment(\.lineInset) private var inset

    var body: some View {
        let theme = settings.theme
        let text = shown(theme)
        HStack(spacing: theme.spacing(2)) {
            Text(title)
                .foregroundStyle(theme.color(.textTertiary))
                .layoutPriority(1)
            Spacer(minLength: 0)
            if marked {
                Mark(text: value)
            } else {
                Text(text)
                    .font(Font(theme.font(mono ? .mono : .body)))
                    .foregroundStyle(theme.color(color))
                    .truncationMode(truncation)
                    .rokanTooltip(String(text.characters), when: .truncated)
                    .textSelection(.enabled)
            }
        }
        .font(Font(theme.font(.body)))
        .lineLimit(1)
        .padding(.horizontal, inset)
        .frame(height: CGFloat(theme.metrics.h28))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(identifier)
    }

    private func shown(_ theme: Theme) -> AttributedString {
        var text = AttributedString(value)
        if let tail {
            var end = AttributedString(tail.text)
            end.foregroundColor = theme.color(tail.color)
            text += AttributedString(" · ") + end
        }
        return text
    }
}
