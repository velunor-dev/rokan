// Pane connection status. Route trust failures through HostKeyPanel. Keep BannerModel state scoped to the
// session because SwiftUI can reuse a pane. Report reconnect failures here without duplicating them in the toolbar.
import RokanCore
import RokanKit
import SwiftUI

struct StatusBanner: View {
    let session: SessionView
    let store: SessionsStore
    @Environment(SettingsStore.self) private var settings
    @State private var login: LoginFailure?
    @State private var showingLogin = false
    @State private var model = BannerModel()
    @State private var hidden = false
    @State private var problem: String?

    var body: some View {
        let theme = settings.theme
        if let issue = session.hostKey {
            HostKeyPanel(session: session, issue: issue, store: store, model: model).id(issue.issue)
        } else if let content = connectionBanner(session: session) {
            VStack(spacing: 0) {
                if !hidden { bar(content, theme: theme) }
            }
            .onChange(of: session.status, initial: true) {
                hidden = false
                problem = nil
                login = store.sessions.loginFailure(session: session.id, generation: session.generation)
                showingLogin = login != nil && store.focusedSession?.id == session.id
            }
            .sheet(isPresented: $showingLogin) {
                if let login { LoginFailureSheet(session: session, failure: login, store: store) }
            }
        }
    }

    private func bar(_ content: ConnectionBanner, theme: Theme) -> some View {
        HStack(spacing: theme.spacing(2)) {
            if content.retrying {
                Spinner().frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
            } else if content.detail != nil {
                Image(icon: .warning).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.statusWarn)).accessibilityHidden(true)
            }
            Text(content.text)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(content.detail == nil ? .textSecondary : .text))
                .rokanTooltip(content.text, when: .truncated)
                .accessibilityIdentifier("banner-\(session.id)")
            if let problem {
                ErrorText(text: problem).rokanTooltip(problem, when: .truncated)
            } else if let detail = content.detail {
                Text(detail).foregroundStyle(theme.color(.textSecondary)).rokanTooltip(detail, when: .truncated)
            }
            Spacer(minLength: 0)
            if content.route, case .ssh(let id, _) = session.target {
                RouteTestButton(connection: id).accessibilityIdentifier("banner-route-\(session.id)")
            }
            if content.edit, case .ssh(let id, _) = session.target {
                EditConnectionButton(connection: login?.connection ?? id, problem: $problem) {}
            }
            if login != nil {
                Button(L("ui-hostkey-details")) { showingLogin = true }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                    .accessibilityIdentifier("login-details")
            }
            if content.reconnect {
                ActionButton(
                    content.retrying ? "ui-session-retry-now" : "ui-session-retry", icon: .arrowClockwise,
                    identifier: "banner-reconnect-\(session.id)", busy: false,
                    error: model.failure(for: session.id), wrapsReason: false
                ) {
                    Task { await model.perform(.reconnect, session: session.id, issue: 0, store: store) }
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            }
            if content.retrying {
                Button(L("ui-host-stop")) { store.sessions.stopReconnecting(session: session.id) }
            } else if content.cancel {
                Button(L("ui-cancel")) { store.sessions.cancelConnection(session: session.id) }
            } else if content.close {
                IconButton(labelID: "ui-close", identifier: "banner-close-\(session.id)") { hidden = true }
            }
        }
        .lineLimit(1)
        .font(Font(theme.font(.body)))
        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h32))
        .background(theme.color(.panel))
    }
}

private struct RouteTestButton: View {
    let connection: String
    @Environment(WindowState.self) private var window

    var body: some View {
        Button { window.route = .terminal(connection: connection) } label: { Label(L("ui-route-title"), icon: .path) }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
    }
}
