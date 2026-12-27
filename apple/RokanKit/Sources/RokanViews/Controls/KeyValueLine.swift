// Selectable detail row. Keep the full value available when truncated and combine it with its title for VoiceOver.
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
    @Environment(SettingsStore.self) private var settings
    @Environment(\.lineInset) private var inset

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            Text(title)
                .foregroundStyle(theme.color(.textTertiary))
                .layoutPriority(1)
            Spacer(minLength: 0)
            if marked {
                Mark(text: value)
            } else {
                Text(value)
                    .font(Font(theme.font(mono ? .mono : .body)))
                    .foregroundStyle(theme.color(color))
                    .truncationMode(truncation)
                    .rokanTooltip(value, when: .truncated)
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
}
