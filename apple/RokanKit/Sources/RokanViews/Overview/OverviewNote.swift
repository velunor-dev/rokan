// The line above the matrix and the topology: how to read them, and what they leave out.
import RokanKit
import SwiftUI

struct OverviewNote<Leading: View, Trailing: View>: View {
    @ViewBuilder let leading: () -> Leading
    @ViewBuilder let trailing: () -> Trailing
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            leading()
            Spacer(minLength: 0)
            trailing()
        }
        .lineLimit(1)
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(.textTertiary))
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h32))
        .background(theme.color(.panel))
        .hairlineBelow()
    }
}

extension View {
    func hairlineBelow() -> some View { modifier(HairlineBelow()) }
}

private struct HairlineBelow: ViewModifier {
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        content.overlay(alignment: .bottom) {
            settings.theme.color(.hairline).frame(height: CGFloat(settings.theme.metrics.separator)).allowsHitTesting(false)
        }
    }
}
