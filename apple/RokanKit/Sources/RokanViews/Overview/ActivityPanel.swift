// Mark alerts seen only when this panel is visible and the app is unlocked.
import RokanCore
import RokanKit
import SwiftUI

struct ActivityPanel: View {
    let reads: @MainActor () -> Bool
    @Environment(ActivityStore.self) private var activity
    @Environment(AppModel.self) private var app
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        let snapshot = activity.snapshot
        let alerts = snapshot.entries.filter(\.alert).count
        let readable = reads() && !app.lock.locked && snapshot.unreadAlerts > 0
        PanelShell(title: L("ui-panel-activity"), embedded: true) {
            SegControl(
                labelID: "ui-panel-activity",
                choices: [
                    Choice(value: false, title: L("ui-activity-all"), identifier: "activity-all"),
                    Choice(value: true, title: L("ui-activity-alerts-only"), identifier: "activity-alerts-only",
                           detail: alerts > 0 ? String(alerts) : nil),
                ],
                selected: snapshot.alertsOnly, size: .compact, pick: activity.setAlertsOnly
            )
            dockControls
        } content: {
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(snapshot.entries, id: \.id) { ActivityRow(entry: $0) }
                }
                .overlayScrollers()
            }
            .overlay {
                if snapshot.entries.isEmpty {
                    EmptyPage(snapshot.alertsOnly ? "ui-activity-no-alerts" : "ui-activity-empty", identifier: "activity-empty")
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: readable ? snapshot.entries.first?.id ?? 0 : nil, initial: true) { _, pending in
            if pending != nil { activity.seen() }
        }
    }
}

struct ActivityRow: View {
    let entry: ActivityEntry
    @Environment(SessionsStore.self) private var sessions
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window

    func text(_ rows: [SessionView]) -> String {
        guard entry.kind == .bell, let session = rows.first(where: { $0.id == entry.session }) else { return entry.text }
        let host = session.name
        let name = session.title.isEmpty || session.title == host ? host : "\(host) · \(session.title)"
        return L("activity-bell", ["name": name])
    }

    static func clock(_ at: Int64) -> String {
        dayTime(seconds: at, withSeconds: false, now: at)
    }

    var time: String { Self.clock(entry.at) }
    var dot: DotStyle {
        switch entry.kind {
        case .connected, .alertCleared: .filled(.statusOk)
        case .disconnected: .hollow(.textTertiary)
        case .transferDone, .managementStarted, .managementDone, .managementInterrupted: .filled(.textTertiary)
        case .failed, .bell, .alertRaised, .transferFailed, .managementFailed: .filled(.statusAlert)
        }
    }

    var body: some View {
        let state: DotState = switch dot {
        case .filled(.statusAlert): .alert
        case .filled(.statusOk): .ok
        default: .offline
        }
        if entry.kind == .bell, let id = entry.session, sessions.snapshot.sessions.contains(where: { $0.id == id }) {
            Button {
                sessions.focus(session: id)
                window.notifications = false
                app.navigate(to: .terminal)
            } label: {
                ListRow(time: time, state: state, text: text(sessions.snapshot.sessions), meta: L("ui-activity-view-session"))
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("activity-session-\(entry.id)")
        } else {
            let local = entry.connection == nil && entry.kind == .bell
            ListRow(time: time, state: state, text: entry.text, meta: local ? L("session-local") : entry.detail.isEmpty ? nil : entry.detail)
        }
    }
}
