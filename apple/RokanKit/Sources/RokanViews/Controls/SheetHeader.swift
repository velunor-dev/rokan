import RokanKit
import SwiftUI

struct SheetHeader<Accessory: View>: View {
    let title: String
    var subtitle: String?
    let closeIdentifier: String
    var canClose = true
    let close: @MainActor () -> Void
    @ViewBuilder var accessory: () -> Accessory
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            Text(title)
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .rokanTooltip(title, when: .truncated)
                .accessibilityAddTraits(.isHeader)
            if let subtitle {
                Text(subtitle)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            accessory()
            IconButton(symbol: .x, label: L("ui-close"), action: close, color: .textSecondary, identifier: closeIdentifier)
                .disabled(!canClose)
        }
        .padding(.leading, theme.spacing(4))
        .padding(.trailing, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h56))
    }
}
