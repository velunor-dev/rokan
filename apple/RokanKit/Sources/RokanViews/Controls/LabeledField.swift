// A small label above a control that names itself to VoiceOver.
import RokanKit
import SwiftUI

struct LabeledField<Content: View>: View {
    let title: String
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(title)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .accessibilityHidden(true)
            content()
        }
    }
}
