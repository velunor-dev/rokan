// Page panel catalogues for DockModel. Keep the terminal slots in sync with the live catalogue's IDs, order and
// default docks, excluding mock samples. WindowState uses those slots for edits without access to the stores.
// Order determines the initial active tab. Avoid subscribing the catalogue to monitor and process samples.
import RokanCore
import RokanKit
import SwiftUI

@MainActor enum Panels {
    static let terminal: [PanelSlot] = [
        ("hosts", Dock.leading), ("files", .bottom), ("transfers", .bottom), ("forwards", .bottom), ("command-history", .bottom),
        ("monitor", .trailing), ("processes", .trailing), ("system", .trailing), ("commands", .trailing),
    ].map { PanelSlot(id: $0, dock: $1) }

    static func list(
        page: AppPage, activity: ActivityStore, hosts: HostsStore, forwards: ForwardsStore, transfers: TransfersStore, commands: CommandsStore,
        files: FilesStore, samples: [Panel], containers: ContainersStore? = nil, manage: ManageStore? = nil, ai: AiStore? = nil,
        tunnels: TunnelStore? = nil, costs: CostsStore? = nil, plugins: PluginsStore? = nil
    ) -> [Panel] {
        switch page {
        case .overview:
            guard hosts.snapshot.total > 0 else { return [hostsPanel(page: page, hosts: hosts)] }
            let snapshot = activity.snapshot
            let log = Panel(
                id: "overview-bottom", title: L("ui-panel-overview-bottom"), icon: .clock, dock: .bottom,
                summary: snapshot.latest?.text, count: Int(snapshot.unreadAlerts), header: true, brief: { AnyView(OverviewBrief()) }
            ) { AnyView(OverviewBottom()) }
            guard let name = hosts.selected?.name ?? tunnels?.topologyDetail()?.title else { return [hostsPanel(page: page, hosts: hosts), log] }
            let detail = Panel(
                id: "host-detail", title: L("ui-host-detail"), icon: .info, dock: .trailing, summary: name, header: true
            ) { AnyView(HostInspectorPanel()) }
            return [hostsPanel(page: page, hosts: hosts), log, detail]
        case .terminal:
            let path = files.snapshot.path
            let browser = Panel(
                id: "files", title: L("ui-panel-files"), icon: .folder, dock: .bottom, summary: path.isEmpty ? nil : path,
                accessory: { AnyView(FilesToolbar()) }
            ) { AnyView(FilesPanel()) }
            let snapshot = transfers.snapshot
            let queue = Panel(
                id: "transfers", title: L("ui-nav-transfers"), icon: .arrowsDownUp, dock: .bottom,
                summary: snapshot.summary.isEmpty ? nil : snapshot.summary, count: Int(snapshot.running)
            ) { AnyView(TransfersPanel()) }
            let running = forwards.snapshot.running
            let tunnels = Panel(
                id: "forwards", title: L("ui-nav-forwards"), icon: .arrowsLeftRight, dock: .bottom,
                summary: labelCount(id: "ui-forwards-running-count", n: running), count: Int(running)
            ) { AnyView(ForwardsPanel()) }
            let history = Panel(
                id: "command-history", title: L("ui-command-history"), icon: .clockCounterClockwise, dock: .bottom,
                summary: labelCount(id: "ui-command-history-count", n: UInt32(commands.snapshot.entries.count))
            ) { AnyView(CommandHistoryPanel()) }
            let monitor = Panel(
                id: "monitor", title: L("ui-panel-monitor"), icon: .gauge, dock: .trailing
            ) { AnyView(MonitorPanel()) }
            let processes = Panel(
                id: "processes", title: L("ui-panel-processes"), icon: .article, dock: .trailing
            ) { AnyView(ProcessesPanel()) }
            let system = Panel(id: "system", title: L("hosts-column-os"), icon: .info, dock: .trailing) {
                AnyView(SystemPanel())
            }
            let quick = Panel(id: "commands", title: L("ui-panel-commands"), icon: .lightning, dock: .trailing) {
                AnyView(CommandPanel())
            }
            return [hostsPanel(page: page, hosts: hosts), browser, queue, tunnels, history, monitor, processes, system, quick] + samples
        case .containers:
            let sidebar = Panel(id: "container-hosts", title: L("ui-panel-hosts"), icon: .hardDrives, dock: .leading, header: true) {
                AnyView(ContainerSidebar())
            }
            guard let containers, containers.selection != nil else { return [sidebar] }
            let detail = Panel(id: "container-detail", title: L("ui-container-details"), icon: .info, dock: .trailing, header: true) {
                AnyView(ContainerInspector())
            }
            guard let row = containers.selected else { return [sidebar, detail] }
            let logs = Panel(id: "container-console", title: L("ui-container-logs"), icon: .textAlignLeft, dock: .bottom,
                             summary: row.name, header: true) { AnyView(ContainerConsole()) }
            return [sidebar, detail, logs]
        case .manage:
            let sidebar = Panel(
                id: "manage-hosts", title: L("ui-panel-hosts"), icon: .hardDrives, dock: .leading, header: true,
                rail: { AnyView(ManageSidebar(compact: true).environment(\.tooltipDelay, 0.5)) }
            ) { AnyView(ManageSidebar()) }
            guard let manage, manage.snapshot.detailShown else { return [sidebar] }
            let detail = Panel(id: "manage-detail", title: manage.section.title, icon: .info, dock: .trailing, header: true) {
                AnyView(ManageInspector())
            }
            return [sidebar, detail]
        case .forwards:
            let filter = Panel(
                id: "forwards-filter", title: L("ui-panel-filter"), icon: .funnelSimple, dock: .leading,
                summary: labelCount(id: "ui-forwards-running-count", n: forwards.snapshot.running), header: true
            ) { AnyView(ForwardsSidebar()) }
            guard let row = forwards.snapshot.rows.first(where: { $0.id == forwards.selection }) else { return [filter] }
            let detail = Panel(
                id: "forward-detail", title: L("ui-forwards-detail"), icon: .info, dock: .trailing,
                summary: row.title, header: true
            ) { AnyView(ForwardDetailPanel()) }
            return [filter, detail]
        case .transfers:
            let filter = Panel(
                id: "transfers-filter", title: L("ui-panel-filter"), icon: .funnelSimple, dock: .leading,
                summary: labelCount(id: "ui-transfers-running-count", n: transfers.snapshot.running), header: true
            ) { AnyView(TransfersSidebar()) }
            guard let row = transfers.selection.flatMap({ transfers.row($0) }) else { return [filter] }
            let detail = Panel(
                id: "transfer-detail", title: L("ui-transfers-detail"), icon: .info, dock: .trailing, summary: row.name,
                header: true
            ) { AnyView(TransferDetailPanel()) }
            return [filter, detail]
        case .ai:
            let sidebar = Panel(id: "ai-sidebar", title: L("ui-nav-ai"), icon: .key, dock: .leading, header: true) {
                AnyView(AiSidebar())
            }
            if let ai, ai.section == .secrets, ai.selectedSecret != nil {
                let detail = Panel(id: "ai-detail", title: L("ui-ai-details"), icon: .lock, dock: .trailing, header: true) {
                    AnyView(AiSecretInspector())
                }
                return [sidebar, detail]
            }
            guard let ai, ai.section == .keys else { return [sidebar] }
            let log = Panel(id: "ai-history", title: L("ui-ai-calls"), icon: .listBullets, dock: .bottom, header: true) {
                AnyView(AiCalls(compact: true))
            }
            guard ai.selected != nil else { return [sidebar, log] }
            let detail = Panel(id: "ai-detail", title: L("ui-ai-details"), icon: .key, dock: .trailing, header: true) {
                AnyView(AiInspector())
            }
            return [sidebar, log, detail]
        case .costs:
            let filter = Panel(
                id: "costs-filter", title: L("ui-panel-filter"), icon: .funnelSimple, dock: .leading,
                summary: costs.map { labelCount(id: "ui-costs-todo-count", n: $0.snapshot.todo) }, header: true
            ) { AnyView(CostsSidebar()) }
            guard let name = costs?.snapshot.detail?.name else { return [filter] }
            let detail = Panel(
                id: "cost-detail", title: L("ui-forwards-detail"), icon: .info, dock: .trailing, summary: name, header: true
            ) { AnyView(CostDetailPanel()) }
            return [filter, detail]
        case .plugins:
            let filter = Panel(
                id: "plugins-filter", title: L("ui-panel-filter"), icon: .funnelSimple, dock: .leading, header: true,
                rail: { AnyView(PluginsSidebar(compact: true).environment(\.tooltipDelay, 0.5)) }
            ) { AnyView(PluginsSidebar()) }
            guard let name = plugins?.snapshot.detail?.name else { return [filter] }
            let detail = Panel(
                id: "plugin-detail", title: L("ui-forwards-detail"), icon: .info, dock: .trailing, summary: name, header: true
            ) { AnyView(PluginDetailPanel()) }
            return [filter, detail]
        case .settings: return []
        }
    }

    private static func hostsPanel(page: AppPage, hosts: HostsStore) -> Panel {
        Panel(
            id: "hosts", title: L("ui-panel-hosts"), icon: .hardDrives, dock: .leading,
            summary: labelCount(id: "ui-panel-hosts-count", n: hosts.snapshot.total), header: true
        ) { AnyView(Sidebar(page: page)) }
    }
}
