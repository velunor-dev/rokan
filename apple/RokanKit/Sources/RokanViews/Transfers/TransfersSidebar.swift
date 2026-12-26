// Transfer filters share snapshot state with TransfersPageModel. Host indicators reflect connected SSH sessions
// independently of transfer progress.
import RokanCore
import RokanKit
import SwiftUI

struct TransfersSidebar: View {
    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(SessionsStore.self) private var sessions

    @Environment(\.dockControls) private var dockControls

    private struct Item {
        var id: String
        var title: String
        var count: UInt32
        var selected: Bool
        var icon: Icon?
        var dot: DotStyle?
        var pick: @MainActor () -> Void
    }

    var body: some View {
        let theme = settings.theme
        let model = TransfersPageModel(store: transfers, status: window.transfersStatus)
        let snapshot = transfers.snapshot
        let filter = snapshot.filter
        let scopes = [
            (TransferScope.all, "all", "ui-transfers-scope-all", snapshot.total, Icon.listBullets),
            (.running, "running", "ui-transfers-scope-running", snapshot.running, .play),
            (.queued, "queued", "ui-transfers-scope-queued", snapshot.queued, .clock),
            (.paused, "paused", "transfer-status-paused", snapshot.paused, .pause),
            (.done, "done", "ui-transfers-scope-done", snapshot.done, .check),
            (.failed, "failed", "ui-transfers-scope-failed", snapshot.failed, .warning),
        ].map { scope, name, titleID, count, icon in
            Item(
                id: "transfers-scope-\(name)", title: L(titleID), count: count, selected: filter.scope == scope, icon: icon
            ) { model.setScope(scope) }
        }
        let directions = [
            (TransferDirection.download, "download", "ui-transfers-download", snapshot.downloads, Icon.arrowDown),
            (.upload, "upload", "ui-transfers-upload", snapshot.uploads, .arrowUp),
        ].map { direction, name, titleID, count, icon in
            Item(
                id: "transfers-direction-\(name)", title: L(titleID), count: count, selected: filter.direction == direction,
                icon: icon
            ) { model.toggleDirection(direction) }
        }
        let connected = Set(
            sessions.snapshot.sessions.compactMap { session -> String? in
                guard session.status == .connected, case .ssh(let connection, _) = session.target else { return nil }
                return connection
            }
        )
        let hosts = snapshot.hosts.map { host in
            Item(
                id: "transfers-host-\(host.connection)", title: host.name, count: host.count,
                selected: filter.connection == host.connection,
                dot: connected.contains(host.connection) ? .filled(.statusOk) : .hollow(.textTertiary)
            ) { model.setHost(host.connection) }
        }
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                TextInput("ui-transfers-filter", text: Binding(get: { filter.query }, set: model.search),
                          identifier: "transfers-filter", placeholder: L("ui-transfers-filter"), showsLabel: false)
                dockControls
            }.dockMoves()
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    SectionTitle(titleID: "ui-transfers-status")
                    ForEach(scopes, id: \.id) { row($0) }
                    SectionTitle(titleID: "ui-transfers-direction")
                    ForEach(directions, id: \.id) { row($0) }
                    if !hosts.isEmpty {
                        SectionTitle(titleID: "ui-transfers-hosts")
                        ForEach(hosts, id: \.id) { row($0) }
                    }
                }
                .overlayScrollers(fade: .background)
            }
            .scrollIndicators(.automatic)
            .padding(theme.spacing(1))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private func row(_ item: Item) -> some View {
        SidebarItem(
            title: item.title, identifier: item.id, selected: item.selected, count: SidebarModel.count(item.count)
        ) {
            if let dot = item.dot {
                Dot(style: dot)
            } else if let icon = item.icon {
                Image(icon: icon).resizable().scaledToFit().foregroundStyle(settings.theme.color(.textSecondary)).accessibilityHidden(true)
            }
        } action: {
            item.pick()
        }
    }
}
