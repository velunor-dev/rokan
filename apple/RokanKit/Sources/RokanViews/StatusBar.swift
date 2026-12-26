// Window status summary. The session total includes local terminals, the connected hosts do not.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct StatusBar: View {
    let version: String
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(SessionsStore.self) private var sessions
    @Environment(HostsStore.self) private var hosts
    @Environment(ForwardsStore.self) private var forwards
    @Environment(TransfersStore.self) private var transfers

    static func dot(connected: UInt32) -> DotStyle {
        connected > 0 ? .filled(.statusOk) : .hollow(.textTertiary)
    }

    var body: some View {
        let theme = settings.theme
        let connected = sessions.snapshot.connectedHosts
        let texts = [
            L("ui-status-connected", ["n": "\(connected)", "total": "\(hosts.snapshot.total)"]),
            L("ui-status-sessions", ["n": "\(sessions.snapshot.sessions.count)"]),
            L("ui-status-forwards", ["n": "\(forwards.snapshot.running)"]),
            transfers.snapshot.statusText,
        ].filter { !$0.isEmpty }
        HStack(spacing: theme.spacing(3)) {
            ForEach(Array(texts.enumerated()), id: \.offset) { index, text in
                HStack(spacing: theme.spacing(3)) {
                    if index == 0 { Dot(style: Self.dot(connected: connected)) }
                    Text(text)
                }
                .accessibilityElement(children: .combine)
            }
            Spacer(minLength: theme.spacing(4))
            if app.verboseLogging {
                Button(L("ui-log-active")) {
                    window.settingsCategory = .general
                    app.navigate(to: .settings)
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.color(.statusWarn))
                .accessibilityLabel(L("ui-log-active"))
                .accessibilityIdentifier("log-marker")
                .layoutPriority(1)
            }
            if app.page == .ai {
                let keys = app.ai.validity.values.count(where: \.active)
                let calls = app.ai.callsToday
                Text(L("ui-ai-status", ["keys": String(keys), "calls": String(calls)]))
                    .accessibilityIdentifier("ai-status")
            }
            if !version.isEmpty {
                Text("v" + version)
                    .font(Font(NSFont.monospacedSystemFont(ofSize: CGFloat(theme.metrics.caption), weight: .regular)))
                    .foregroundStyle(theme.color(.textTertiary))
            }
        }
        .font(Font(theme.font(.small))).numeric()
        .foregroundStyle(theme.color(.textSecondary))
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h24))
        .background(theme.color(.panel))
        .overlay(alignment: .top) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
    }
}
