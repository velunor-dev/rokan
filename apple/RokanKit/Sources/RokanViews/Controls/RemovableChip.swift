// A word in an outlined capsule with a button that takes it away.
import RokanKit
import SwiftUI

struct RemovableChip: View {
    let title: String
    let identifier: String
    let remove: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: 0) {
            Text(title)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.text))
                .lineLimit(1)
                .truncationMode(.middle)
                .rokanTooltip(title, when: .truncated)
                .frame(maxWidth: 6 * theme.spacing(6))
                .padding(.leading, theme.spacing(1))
            Button(action: remove) {
                Image(icon: .x)
                    .glyph(theme.spacing(1))
                    .foregroundStyle(theme.color(.textTertiary))
                    .frame(width: CGFloat(theme.metrics.h20), height: CGFloat(theme.metrics.h24))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L("ui-remove-named", ["name": title]))
            .accessibilityIdentifier("\(identifier)-remove")
        }
        .overlay(Capsule().strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator)).allowsHitTesting(false))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}
