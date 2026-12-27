// The page of one plugin on the host of the management page. The sidebar chooses it; the plugins page installs others.
import RokanCore
import RokanKit
import SwiftUI

struct PluginActivity: Equatable {
    let host: String
    let task: PluginRunView?

    func announcement(after old: Self) -> String? {
        guard host == old.host, let task, let previous = old.task, let run = previous.run else { return nil }
        return previous.tone == .running && task.run == run && task.id == previous.id && task.tone != .running ? task.title : nil
    }
}

struct HostPluginPage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let plugins = store.plugins
        let pane = plugins.pane
        let row = pane.rows.first { $0.id == pane.selected }
        ManageToolbar(title: row?.name) {
            EmptyView()
        } actions: {
            if let row { PluginMenu(buttons: row.menu) { store.runPlugin(row.id, $0) } }
        }
        if let row {
            PanelHeader(trailing: theme.spacing(2)) {
                Text(verbatim: row.headline).rokanTooltip(row.headline, when: .truncated)
                if pane.loading { Spinner() }
                Spacer(minLength: 0)
                if pane.view == .page, let stamp = plugins.page?.readAt {
                    Text(L("plugin-view-read-at", ["time": dayTime(seconds: Int64(stamp), withSeconds: false)])).numeric()
                }
                if let update = row.update {
                    if let text = row.updateText { Text(verbatim: text).rokanTooltip(text, when: .truncated) }
                    command(update, of: row.id)
                }
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .onChange(of: PluginActivity(host: store.snapshot.connection, task: pane.task)) { old, next in
                if let title = next.announcement(after: old) { AccessibilityNotification.Announcement(title).post() }
            }
        } else if pane.loading {
            PanelHeader { Spinner() }
        }
        if let issue = pane.issue {
            PanelBanner(title: issue.message, detail: issue.detail, alert: true)
        }
        if let notice = pane.notice {
            PanelBanner(title: notice, dismiss: store.dismissPluginNotice)
        }
        if let row {
            if let task = pane.task {
                PluginTaskBanner(task: task, page: pane.view == .page)
            }
            GuardFeedback(detail: pane.portNote)
            switch pane.view {
            case .notice(let title, let detail, let raw, let button):
                ContentUnavailableView {
                    theme.emptyStateLabel(title, icon: .warning)
                } description: {
                    Text(verbatim: detail)
                    if let raw {
                        Text(verbatim: raw).font(Font(theme.font(.mono))).textSelection(.enabled)
                            .padding(theme.spacing(2)).background(theme.color(.field))
                    }
                } actions: {
                    if let button { command(button, of: row.id) }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .page, .task:
                if let task = pane.task, pane.view == .task || plugins.showsOutput {
                    PluginTaskOutput(task: task)
                } else if pane.view == .page, let page = plugins.page {
                    PluginPageView(page: page).id(page.id)
                }
            case nil: EmptyView()
            }
        }
    }

    private func command(_ button: PluginButton, of id: String) -> some View {
        PluginCommandButton(button: button, identifier: "plugin-button-\(id)") { store.runPlugin(id, button.command) }
    }
}
