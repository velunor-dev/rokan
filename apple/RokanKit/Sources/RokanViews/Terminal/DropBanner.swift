// Terminal attachment feedback. Offer explicit insertion for paths TerminalDrops could not safely insert
// automatically. A disconnected session cannot accept the pending text.
import RokanCore
import RokanKit
import SwiftUI

struct DropBanner: View {
    let session: SessionView
    let drops: TerminalDrops
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if let note = drops.note(for: session.id) {
            let theme = settings.theme
            let identifier = "drop-banner-\(session.id)"
            HStack(spacing: theme.spacing(2)) {
                switch note {
                case .sending:
                    text(L("ui-terminal-uploading"), color: .textSecondary)
                case .ready:
                    text(L("ui-terminal-uploaded"), color: .text)
                    ActionButton(title: L("ui-terminal-insert-path"), icon: nil, identifier: "\(identifier)-insert", busy: false, error: nil) {
                        drops.insert(session.id)
                    }
                    .disabled(session.status != .connected)
                    .fixedSize()
                    .layoutPriority(1)
                case .failed(let reason):
                    text(reason, color: .statusWarn)
                }
                Spacer(minLength: 0)
                if note != .sending {
                    IconButton(labelID: "ui-banner-dismiss", identifier: "\(identifier)-dismiss") {
                        drops.dismiss(session.id)
                    }
                    .rokanTooltip(L("ui-banner-dismiss"))
                }
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(minHeight: CGFloat(theme.metrics.h32))
            .background(theme.color(.panel))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(identifier)
        }
    }

    private func text(_ value: String, color: ThemeColorName) -> some View {
        Text(verbatim: value)
            .font(Font(settings.theme.font(.body)))
            .foregroundStyle(settings.theme.color(color))
            .fixedSize(horizontal: false, vertical: true)
    }
}
