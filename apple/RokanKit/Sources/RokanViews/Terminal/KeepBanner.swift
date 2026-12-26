// Kept sessions run as the login account. They need the program even when the service is
// stopped or this account cannot manage it. The core gives the agent only while the pane is on the server that
// the monitor watches, so a pane left on a former server offers no installation.
import RokanCore
import RokanKit
import SwiftUI

struct KeepBanner: View {
    let session: SessionView
    let store: SessionsStore
    @State private var installing = PickStatus()

    var body: some View {
        if session.agentForwardingRefused {
            let content = KeepBannerContent(text: L("ui-session-agent-forwarding-refused"), note: nil, install: false, busy: false)
            Row(content: content, id: "forwarding-\(session.id)", error: nil, install: {}) {
                store.dismissAgentRefusal(session: session.id)
            }
        }
        if let notice = session.keepNotice {
            Monitored(session: session, notice: notice, store: store, installing: installing)
        }
    }

    private struct Monitored: View {
        let session: SessionView
        let notice: KeepNotice
        let store: SessionsStore
        let installing: PickStatus
        @Environment(MonitorStore.self) private var monitor

        var body: some View {
            let agent = monitor.agent(session: session.id, in: store)
            Row(content: keepBanner(notice: notice, agent: agent), detail: agent?.detail, id: session.id, error: installing.error) {
                installing.run { try await store.installAgent(session: session.id) }
            } dismiss: {
                store.dismissKeepNotice(session: session.id)
            }
        }
    }

    struct Row: View {
        let content: KeepBannerContent
        var detail: String?
        let id: String
        let error: String?
        let install: @MainActor () -> Void
        let dismiss: @MainActor () -> Void
        @Environment(SettingsStore.self) private var settings

        var body: some View {
            let theme = settings.theme
            HStack(spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: content.text)
                        .foregroundStyle(theme.color(.textSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("keep-banner-text-\(id)")
                    if let detail, content.install || content.busy {
                        Text(verbatim: detail)
                            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let note = content.note {
                        Text(verbatim: note)
                            .foregroundStyle(theme.color(.textTertiary))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let error, !error.isEmpty, content.install || content.busy {
                        ErrorText(text: error)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                if content.busy {
                    Spinner()
                        .frame(width: CGFloat(theme.metrics.icon), height: CGFloat(theme.metrics.icon))
                }
                if content.install {
                    MonitorAgentRow.button(.install, identifier: "keep-install-\(id)", error: error.map { _ in "" }, act: install)
                        .fixedSize()
                        .layoutPriority(1)
                }
                Spacer(minLength: 0)
                IconButton(labelID: "ui-banner-dismiss", identifier: "keep-dismiss-\(id)", action: dismiss)
                    .rokanTooltip(L("ui-banner-dismiss"))
            }
            .font(Font(theme.font(.body)))
            .padding(.horizontal, theme.spacing(2))
            .padding(.vertical, theme.spacing(1))
            .frame(minHeight: CGFloat(theme.metrics.h32))
            .background(theme.color(.panel))
            .rokanTooltip(content.text, when: .truncated)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("keep-banner-\(id)")
        }
    }
}
