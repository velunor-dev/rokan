// Selected host inspector, or that of the selected line of the topology: only one of the two is ever selected. Keep monitor
// and process claims outside collapsible sections and use a distinct owner from the terminal panels. See Claims for
// overlapping lifetimes. Reading the agent also has the desktop switches follow it, the core tells no change of its own.
// The terminal system panel shares the inspector's lines.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct HostInspectorModel {
    enum Action: String {
        case terminal, files, forward
    }

    let row: HostRow
    let session: SessionTarget?
    let actions: [Action]
    let details: HostDetails

    init(row: HostRow, usage: HostUsage?) {
        let connected = if case .connected = row.status { true } else { false }
        self.row = row
        session = connected ? .ssh(connection: row.id, name: row.name) : nil
        actions = connected ? [.terminal, .files, .forward] : []
        details = hostDetails(row: row, usage: usage)
    }

    var connected: Bool { session != nil }

    static func target(_ session: SessionTarget?, monitor: MonitorStore, visible: Bool) -> String? {
        MonitorFollow.target(focused: session, enabled: monitor.enabled, visible: visible)
    }
}

struct HostInspectorPanel: View {
    @Environment(AppModel.self) private var model
    @Environment(HostsStore.self) private var hosts
    @Environment(EditorStore.self) private var editor
    @Environment(KeysStore.self) private var keys
    @Environment(ForwardsStore.self) private var forwards
    @Environment(MonitorStore.self) private var monitor
    @Environment(ProcessesStore.self) private var processes
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @State private var owner = UUID().uuidString

    var body: some View {
        let shown = hosts.selected.map { HostInspectorModel(row: $0, usage: monitor.usage[$0.id]) }
        let target = HostInspectorModel.target(shown?.session, monitor: monitor, visible: window.visible)
        VStack(spacing: 0) {
            if let detail = model.tunnels.topologyDetail() {
                TopologyInspector(detail: detail)
            } else if let shown {
                HostInspector(
                    model: shown,
                    actions: HostActions(
                        model: model, pins: model.pins, hosts: hosts, editor: editor, keys: keys, settings: settings,
                        window: window, status: window.overviewStatus, confirmer: confirmer, pasteboard: pasteboard
                    )
                ) {
                    forwards.beginNew(origin: .page, connection: shown.row.id)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onAppear {
            monitor.claim(owner, connection: target)
            processes.claim(owner, connection: target)
        }
        .onChange(of: target) { _, target in
            monitor.follow(target, by: owner)
            processes.follow(target, by: owner)
        }
        .onDisappear {
            monitor.release(owner)
            processes.release(owner)
        }
    }
}

struct HostInspector: View {
    let model: HostInspectorModel
    let actions: HostActions
    let forward: @MainActor () -> Void
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @Environment(ProcessesStore.self) private var processes
    @Environment(AppModel.self) private var app
    @Environment(\.dockControls) private var dockControls
    private var theme: Theme { settings.theme }
    private var usage: HostUsage? { monitor.usage[model.row.id] }

    static func actionSpacing(_ theme: Theme) -> CGFloat {
        theme.spacing(["en", "ru"].contains(Labels.shared.language) ? 0 : 1)
    }

    var body: some View {
        let host = model.row.id
        let desktop = model.connected && app.desktops.has(host)
        let card = desktop ? app.desktops.cards[host] : nil
        let settable = monitor.agent(connection: host) != nil && app.desktops.settable(host)
        VStack(spacing: 0) {
            header
            if model.connected {
                HStack(spacing: Self.actionSpacing(theme)) {
                    ForEach(model.actions, id: \.self) { tile($0) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, theme.spacing(3))
                .padding(.bottom, theme.spacing(2))
            }
            DetailSections(
                page: "overview", order: DetailOrder(ids: ["desktop", "resources", "system", "costs", "processes", "containers"], closed: ["system"]),
                hidden: Set(model.connected ? [] : ["resources", "processes", "containers"])
                    .union(card?.picture == nil && !settable ? ["desktop"] : [])
                    .union(desktop || usage?.distroId == "windows" ? ["containers"] : [])
            ) { id, expanded in
                switch id {
                case "desktop":
                    let monitors = card?.picture.map { labelCount(id: "desktop-monitors", n: UInt32($0.monitors.count)) }
                    section(L("ai-desktop"), meta: monitors, expanded: expanded) {
                        DesktopDetail(host: host, card: card, settable: settable)
                    }
                case "resources": readings(expanded)
                case "system":
                    section(L("hosts-column-os"), meta: model.details.summary, expanded: expanded, rows: model.details.lines.count) {
                        Self.lines(theme, model.details.lines, identifier: "host-detail").padding(theme.spacing(3))
                    }
                case "costs":
                    HostCostsSection(connection: model.row.id, expanded: expanded)
                case "processes":
                    let snapshot = processes.snapshot
                    let by = snapshot.sort.column == "cpu" ? L("ui-host-by-cpu") : TopProcesses.title(snapshot)
                    section(L("ui-panel-processes"), meta: by, expanded: expanded, rows: 1 + min(3, processes.rows.count)) {
                        if snapshot.connection == model.row.id, snapshot.status == .live || snapshot.status == .stale {
                            ProcessSummary(rows: processes.rows.prefix(3), identifier: "host-detail-process")
                        } else {
                            ListRow(text: MonitorDisplay.dash)
                        }
                    }
                default:
                    let count = monitor.connection == model.row.id ? monitor.host?.containers.count : nil
                    section(L("ui-nav-containers"), meta: count.map(String.init), expanded: expanded, rows: count) {
                        ContainerSummary(connection: model.row.id, showUptime: true)
                    }
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("host-detail")
    }

    private func section<Content: View>(
        _ title: String, meta: String? = nil, expanded: Binding<Bool>, rows: Int? = nil, @ViewBuilder content: @escaping () -> Content
    ) -> some View {
        PanelShell(title: title, meta: meta, monitor: true, expanded: expanded, expansionRows: rows, trailing: { EmptyView() }, content: content)
    }

    private var header: some View {
        let row = model.row
        return HStack(spacing: theme.spacing(1)) {
            Dot(style: .host(row.status))
            Text(verbatim: row.name)
                .font(Font(theme.font(.title, weight: .semibold)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .truncationMode(.middle)
                .rokanTooltip(row.name, when: .truncated)
                .accessibilityIdentifier("host-detail-name")
            if let usage, !usage.latencyText.isEmpty {
                Text(usage.latencyText).font(Font(theme.font(.small))).numeric()
                    .foregroundStyle(theme.color(usage.latencyHigh ? .statusWarn : .textTertiary))
                    .fixedSize()
            }
            Spacer(minLength: 0)
            if !model.connected {
                let action = HostRowAction.primary(row.status)
                let icon: Icon = switch action {
                case .cancel: .x
                case .stop: .stop
                case .edit: .pencilSimple
                case .retry: .arrowClockwise
                case .fingerprint: .key
                default: .power
                }
                Button { Task { await actions.connection(row) } } label: {
                    HStack(spacing: theme.spacing(0)) {
                        Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall))
                            .foregroundStyle(theme.color(.icon)).accessibilityHidden(true)
                        Text(L(action.label))
                    }
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                .fixedSize()
                .accessibilityIdentifier("host-detail-\(action.rawValue)")
            }
            IconButton(
                symbol: row.favorite ? .starFill : .star,
                label: L(row.favorite ? "ui-host-action-unfavorite" : "ui-host-action-favorite"),
                action: { Task { await actions.perform(row.favorite ? .unfavorite : .favorite, rows: [row]) } },
                identifier: "host-detail-favorite"
            )
            RokanMenu {
                MenuEntry(title: L("ui-host-action-edit"), icon: hostActionIcon(action: .edit), identifier: "host-detail-edit") { Task { await actions.perform(.edit, rows: [row]) } }
                MenuEntry(title: L("ui-bench-open"), icon: .lightning, identifier: "host-detail-bench") {
                    actions.window.bench = BenchRequest(connection: row.id, name: row.name, page: .confirm)
                }
                MenuEntry(title: L("ui-route-open"), icon: .path, identifier: "host-detail-route") { actions.window.route = .host(connection: row.id) }
                MenuEntry(title: L("ui-host-action-forward-to"), icon: hostActionIcon(action: .forwardToHost), identifier: "host-detail-forward-to") {
                    Task { await actions.perform(.forwardToHost, rows: [row]) }
                }
                MenuEntry(title: L("ui-host-action-copy-address"), icon: hostActionIcon(action: .copyAddress), identifier: "host-detail-copy") { actions.copyAddress(row.id) }
                if actions.hosts.hosts.canDisconnect(id: row.id) {
                    MenuEntry(title: L("ui-host-action-disconnect"), icon: .x, danger: true, identifier: "host-detail-disconnect") { actions.hosts.disconnect(id: row.id) }
                }
            } label: {
                Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon))
                    .frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h32))
            }
            .fixedSize()
            .accessibilityLabel(L("ui-more"))
            .accessibilityIdentifier("host-detail-more")
            dockControls
        }
        .padding(.leading, theme.spacing(3))
        .padding(.trailing, theme.spacing(0))
        .frame(height: CGFloat(theme.metrics.h44))
    }

    private func tile(_ action: HostInspectorModel.Action) -> some View {
        let (icon, label, help): (Icon, String, String) = switch action {
        case .terminal: (.terminalWindow, "ui-nav-terminal", "ui-tip-host-terminal")
        case .files: (.folder, "ui-panel-files", "ui-tip-host-files")
        case .forward: (.arrowsLeftRight, "ui-host-action-forward", "ui-tip-host-forward")
        }
        return Button { run(action) } label: {
            HStack(spacing: Self.actionSpacing(theme)) {
                Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                Text(L(label)).lineLimit(1)
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .rokanTooltip(L(help))
        .accessibilityIdentifier("host-detail-\(action.rawValue)")
    }

    private func run(_ action: HostInspectorModel.Action) {
        let id = model.row.id
        switch action {
        case .terminal: Task { await actions.terminal(id) }
        case .files: Task { await actions.files(id) }
        case .forward: forward()
        }
    }

    @ViewBuilder private func readings(_ expanded: Binding<Bool>) -> some View {
        let state = MonitorPanel.display(focused: model.session, store: monitor).state
        let meta = if case .live(let live) = state {
            labelCount(id: "ui-host-detail-cpu", n: UInt32(live.cores.count))
        } else { "" }
        let failures: [MonitorItem] = if case .live(let live) = state {
            live.items.filter { ["cpu", "memory", "disk"].contains($0.id) && $0.failedAt != nil }
        } else { [] }
        let rows = if case .live(let live) = state {
            failures.count + 2 + (live.swap == nil ? 0 : 1) + live.filesystems.count
        } else { 1 }
        section(L("ui-host-resources"), meta: meta, expanded: expanded, rows: rows) {
            VStack(spacing: 0) {
                switch state {
                case .live(let live):
                    ForEach(failures.indexed, id: \.element.id) { index, item in
                        ReadingFailure(item: item, connection: live.connection).modifier(ExpansionRow(index: index))
                    }
                    let load = live.minuteLoad.map { " · \(L("ui-monitor-load-minute")) \($0)" }
                    let cpu = MonitorDisplay.Value(text: live.cpu.text + (load ?? ""), level: live.cpu.level, fraction: live.cpu.fraction, alarm: live.cpu.alarm)
                    resource(L("ui-monitor-cpu"), cpu, id: "cpu", help: load.map { _ in L("ui-host-load", ["values": live.load]) })
                        .modifier(ExpansionRow(index: failures.count))
                    resource(L("ui-monitor-memory"), live.memory, id: "memory")
                        .modifier(ExpansionRow(index: failures.count + 1))
                    if let swap = live.swap {
                        resource(L("ui-monitor-swap"), swap, id: "swap")
                            .modifier(ExpansionRow(index: failures.count + 2))
                    }
                    ForEach(live.filesystems.indexed, id: \.offset) { n, disk in
                        resource(disk.path, .init(text: disk.share, level: disk.level, fraction: disk.fraction),
                                 id: "filesystem-\(n)")
                            .modifier(ExpansionRow(index: rows - live.filesystems.count + n))
                    }
                case .off, .localOff: ListRow(text: L("ui-monitor-off"))
                case .waiting: InitialReadings()
                case .none: ListRow(text: L("ui-monitor-waiting"))
                case .status(let text): ListRow(text: text)
                case .needsAgent(let title, let connection): AgentRequired(title: title, connection: connection).id(connection)
                case .failure(let item, let connection): ReadingFailure(item: item, connection: connection)
                }
            }
        }
    }

    private func resource(_ title: String, _ value: MonitorDisplay.Value, id: String, help: String? = nil) -> some View {
        let key = id.hasPrefix("filesystem-") ? "disk" : id == "swap" ? "memory" : id
        let item = monitor.host?.items.first { $0.id == key }
        return HStack(spacing: 0) {
            LiveMonitor.usage(theme, title, value, identifier: "host-detail-\(id)", help: help)
                .staleReading((item?.staleSeconds ?? 0) > 0 || item?.failedAt != nil)
            if let item { ReadingIndicator(item: item) }
        }
    }

    static func lines(_ theme: Theme, _ lines: [DetailLine], identifier: String) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            ForEach(lines.indexed, id: \.element.id) { index, line in
                HStack(alignment: .firstTextBaseline, spacing: theme.spacing(2)) {
                    Text(verbatim: line.title).foregroundStyle(theme.color(.textTertiary)).fixedSize()
                    Spacer(minLength: theme.spacing(2))
                    Text(verbatim: line.value)
                        .font(Font(theme.font(line.mono ? .mono : .body)))
                        .foregroundStyle(theme.color(.text))
                        .multilineTextAlignment(.trailing)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .font(Font(theme.font(.body)))
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("\(identifier)-\(line.id)")
                .modifier(ExpansionRow(index: index))
            }
        }
    }
}
