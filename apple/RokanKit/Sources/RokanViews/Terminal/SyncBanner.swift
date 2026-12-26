// Shared-input participation for a connected pane. Keep the recipient count readable in narrow panes and
// use the session snapshot as the authority for inclusion.
import RokanCore
import RokanKit
import SwiftUI

struct SyncBanner: View {
    struct Content: Equatable {
        let text: String
        let action: String
        let receiving: Bool
    }

    let session: SessionView
    let store: SessionsStore
    @Environment(SettingsStore.self) private var settings

    static func content(for session: SessionView, snapshot: SessionsSnapshot) -> Content? {
        guard snapshot.syncInput, session.status == .connected else { return nil }
        guard session.receiving else {
            return Content(text: L("ui-sync-not-receiving"), action: L("ui-sync-include"), receiving: false)
        }
        let others = snapshot.sessions.filter { $0.receiving && $0.id != session.id }.count
        return Content(text: labelCount(id: "ui-sync-receiving", n: UInt32(others)), action: L("ui-sync-exclude"), receiving: true)
    }

    var body: some View {
        let theme = settings.theme
        if let content = Self.content(for: session, snapshot: store.snapshot) {
            HStack(spacing: theme.spacing(2)) {
                Text(content.text)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(content.receiving ? .statusWarn : .textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                ActionButton(title: content.action, icon: nil, identifier: "sync-toggle-\(session.id)", busy: false, error: nil) {
                    store.setReceiving(session: session, on: !content.receiving)
                }
                .fixedSize()
                .layoutPriority(1)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(minHeight: CGFloat(theme.metrics.h32))
            .background(theme.color(.panel))
            .rokanTooltip(content.text, when: .truncated)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("sync-banner-\(session.id)")
        }
    }
}
