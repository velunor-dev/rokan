// Terminal monitor panel. Claim both stores by panel instance because a replacement can mount before the old
// one disappears. See Claims for ownership. Keep enable errors visible across state changes because the setting
// can take effect before persistence fails. Use positional row IDs where sanitized names can collide. Preserve
// available space in filesystem help and spoken values. GPU load has no configurable alert limit,
// so only its display uses a fixed 90% threshold.
//
// The core puts the latency targets behind the network widget, or behind all widgets without one. Attached to the
// network they are passed and moved with it, without it nothing that moves comes after them.
import RokanCore
import RokanKit
import SwiftUI

enum MonitorFollow {
    static func target(focused: SessionTarget?, enabled: Bool, visible: Bool, localId: String? = nil) -> String? {
        enabled && visible ? MonitorDisplay.connection(of: focused, localId: localId) : nil
    }
}

struct MonitorOff: View {
    let page: String
    let enabling: PickStatus
    @Environment(MonitorStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(2)) {
            EmptyPage("ui-monitor-off", identifier: "\(page)-off").fixedSize(horizontal: false, vertical: true)
            ActionButton("ui-monitor-enable", icon: nil, identifier: "\(page)-enable", busy: false, error: enabling.error) {
                MonitorPanel.turnOn(store, status: enabling)
            }
        }
        .padding(theme.spacing(3))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct LocalMonitorOff: View {
    @Environment(SettingsStore.self) private var settings
    @State private var enabling = PickStatus()

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(2)) {
            Text(L("ui-monitor-local-off"))
                .foregroundStyle(theme.color(.text))
                .accessibilityIdentifier("monitor-local-off")
            Text(L("ui-monitor-local-off-hint"))
                .foregroundStyle(theme.color(.textTertiary))
                .multilineTextAlignment(.center)
            ActionButton("ui-monitor-enable", icon: nil, identifier: "monitor-local-enable", busy: false, error: enabling.error) {
                enabling.run { try await settings.setMonitorLocal(true) }
            }
        }
        .font(Font(theme.font(.body)))
        .padding(theme.spacing(3))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

struct MonitorPanel: View {
    @Environment(SessionsStore.self) private var sessions
    @Environment(MonitorStore.self) private var store
    @Environment(ProcessesStore.self) private var processes
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @State private var owner = UUID().uuidString
    @State private var enabling = PickStatus()

    static func display(focused: SessionTarget?, store: MonitorStore, localEnabled: Bool = true) -> MonitorDisplay {
        MonitorDisplay.make(
            target: focused, localId: store.localId, enabled: store.enabled, localEnabled: localEnabled,
            followed: store.connection, host: store.host, points: store.points,
            tier: store.tier, network: store.network, io: store.io
        )
    }

    static func word(_ level: MonitorLevel) -> String? {
        switch level {
        case .normal: nil
        case .high: L("ui-monitor-high")
        case .alert: L("ui-monitor-alert")
        }
    }

    static func levelHelp(_ value: MonitorDisplay.Value) -> String? {
        value.level == .normal ? nil : levelHint(reading: value.level, alarm: value.alarm)
    }

    static func spoken(_ text: String, _ level: MonitorLevel) -> String {
        word(level).map { "\(text), \($0)" } ?? text
    }

    static func turnOn(_ store: MonitorStore, status: PickStatus) {
        status.run { try await store.setEnabled(true) }
    }

    static func failure(_ state: MonitorDisplay.State, error: String?) -> String? {
        state == .off ? nil : error
    }

    var body: some View {
        let focused = sessions.focusedSession?.target
        let target = MonitorFollow.target(focused: focused, enabled: store.enabled, visible: window.visible, localId: settings.monitorLocal ? store.localId : nil)
        let display = Self.display(focused: focused, store: store, localEnabled: settings.monitorLocal)
        let state = display.state
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            if let failure = Self.failure(state, error: enabling.error) {
                ErrorText(text: failure)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.top, theme.spacing(2))
                    .accessibilityIdentifier("monitor-enable-error")
            }
            if let error = window.widgetStatus.error {
                ErrorText(text: error)
            }
            if window.editingWidgets {
                if case .live(let live) = state {
                    WidgetEditor(live: live).id(live.connection)
                } else {
                    WidgetEditor(live: nil)
                }
            } else if let agent = display.recovery {
                ScrollView {
                    content(state)
                    if case .status = state, store.host?.usage.status == .unsupported {
                        Button(L("ui-retry")) { store.retry("host", for: agent.connection) }
                            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                            .accessibilityIdentifier("monitor-retry-host")
                    }
                }
                AgentControls(agent: agent).id(agent.connection)
            } else {
                content(state)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("monitor-panel")
        .onAppear {
            store.claim(owner, connection: target)
            processes.claim(owner, connection: target)
        }
        .onChange(of: target) { _, target in
            store.follow(target, by: owner)
            processes.follow(target, by: owner)
        }
        .onDisappear {
            store.release(owner)
            processes.release(owner)
        }
    }

    @ViewBuilder private func content(_ state: MonitorDisplay.State) -> some View {
        let theme = settings.theme
        switch state {
        case .none:
            EmptyPage("ui-monitor-none", identifier: "monitor-none")
        case .localOff:
            LocalMonitorOff()
        case .off:
            MonitorOff(page: "monitor", enabling: enabling)
        case .waiting:
            InitialReadings()
        case .needsAgent(let title, let connection):
            ScrollView { AgentRequired(title: title, connection: connection).id(connection) }
        case .failure(let item, let connection):
            ReadingFailure(item: item, connection: connection)
        case .status(let text):
            Text(verbatim: text)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textTertiary))
                .accessibilityIdentifier("monitor-status")
                .padding(theme.spacing(3))
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .live(let live):
            LiveMonitor(live: live).id(live.connection)
        }
    }
}

struct InitialReadings: View {
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            ListRow(text: L("ui-monitor-cpu"), meta: MonitorDisplay.dash)
            MonitorGrid(theme: theme, ticks: MonitorGrid.percent)
                .background {
                    LivePlot(chart: .recent(above: [.init(values: [], color: .chartBlue, dashed: false)]), theme: theme, animate: false)
                }
                .frame(height: 96 * CGFloat(theme.metrics.scale))
                .padding(.top, 2 * CGFloat(theme.metrics.scale))
                .overlay {
                    Text(L("ui-monitor-fetching")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
            ListRow(text: L("ui-monitor-memory"), meta: MonitorDisplay.dash)
            ListRow(text: L("ui-monitor-swap"), meta: MonitorDisplay.dash)
        }
        .accessibilityIdentifier("monitor-waiting")
    }
}

extension View {
    func staleReading(_ stale: Bool) -> some View {
        saturation(stale ? 0 : 1).opacity(stale ? 0.55 : 1)
    }
}

struct ReadingIndicator: View {
    let item: MonitorItem
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let side = CGFloat(theme.metrics.iconSmall)
        if item.failedAt != nil {
            Image(icon: .warningCircle).glyph(side)
                .foregroundStyle(theme.color(.statusWarn))
                .accessibilityLabel(item.reason)
        } else if item.staleSeconds > 0 {
            let stale = RokanCore.staleReading(seconds: item.staleSeconds)
            let label = stale.hint
            Label(stale.updated, icon: .clock)
                .imageScale(.small)
                .foregroundStyle(theme.color(.statusWarn))
                .font(Font(theme.font(.small)))
                .rokanTooltip(label)
        } else if item.updating {
            HStack(spacing: theme.spacing(1)) {
                Spinner().frame(width: side, height: side).accessibilityHidden(true)
                Text(L("ui-monitor-updating")).font(Font(theme.font(.small)))
            }
        }
    }
}

private struct AgentControls: View {
    let agent: MonitorDisplay.Agent
    @Environment(MonitorStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @State private var changing = PickStatus()
    @State private var acted: String?

    var body: some View {
        let theme = settings.theme
        MonitorAgentRow(agent: agent, error: MonitorAgentRow.failure(agent, acted: acted, error: changing.error)) { action in
            acted = agent.connection
            MonitorAgentRow.act(action, connection: agent.connection, store: store, status: changing, confirmer: confirmer)
        }
        .disabled(changing.isWriting)
        .padding(.vertical, theme.spacing(1))
        .padding(.horizontal, theme.spacing(3))
        .overlay(alignment: .top) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
    }
}

struct ReadingFailure: View {
    let item: MonitorItem
    let connection: String
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var store
    @State private var open = false

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            HStack {
                Label(L("ui-monitor-unavailable"), icon: .warning).foregroundStyle(theme.color(.textAlert))
                if let at = item.failedAt {
                    let seconds = Int64(at / 1000)
                    Text(verbatim: dayTime(seconds: seconds, withSeconds: true, now: seconds)).numeric()
                }
                Spacer(minLength: 0)
                Button { store.retry(item.id, for: connection) } label: {
                    Label(L("ui-retry"), icon: .arrowClockwise)
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                .disabled(item.updating)
                .accessibilityIdentifier("monitor-retry-\(item.id)")
            }
            Text(item.reason).fixedSize(horizontal: false, vertical: true)
            if connection != store.localId, item.id != "host", store.host?.items.contains(where: { $0.failedAt == nil }) == true {
                Text(L("ui-monitor-partial")).fixedSize(horizontal: false, vertical: true)
            }
            if !item.detail.isEmpty {
                DisclosureGroup(L(item.detail.hasPrefix("/proc/") || item.detail == "df" ? "ui-monitor-source" : "ui-monitor-error"), isExpanded: $open) {
                    Text(verbatim: item.detail).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .font(Font(theme.font(.small)))
        .imageScale(.small)
        .foregroundStyle(theme.color(.textSecondary))
        .padding(theme.spacing(2))
    }
}

struct LiveMonitor: View {
    @Environment(WindowState.self) private var window
    let live: MonitorDisplay.Live
    @Environment(MonitorStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var coresOpen = false
    @Environment(ProcessesStore.self) private var processes
    @Environment(AppModel.self) private var app

    private var theme: Theme { settings.theme }

    var body: some View {
        let sections = monitorSections(items: settings.monitorWidgets)
        let snapshot = processes.snapshot
        let hidden = Set(hiddenSections(
            local: live.connection == store.localId, gpus: !live.gpus.isEmpty, sameHost: snapshot.connection == live.connection,
            status: snapshot.status, hasRows: !processes.rows.isEmpty
        ))
        if !live.note.isEmpty {
            ListRow(text: live.note).accessibilityIdentifier("monitor-status")
        }
        DetailSections(
            page: "terminal",
            order: DetailOrder(ids: sections.map(\.id), closed: Set(sections.filter(\.collapsed).map(\.id)),
                               roles: Self.roles(sections)),
            hidden: hidden, enabled: !window.widgetStatus.isWriting,
            reorder: { window.moveWidget($0, to: $1, settings: settings) }
        ) { id, expanded in
            if id == "gpu", let chart = live.gpuChart {
                gpu(chart, expanded: expanded)
            } else if id == "targets" {
                LatencySection(connection: live.connection, expanded: expanded)
            } else if id == "containers" {
                PanelShell(title: L("ui-nav-containers"), monitor: true, expanded: expanded, expansionRows: store.host?.containers.count) {
                    EmptyView()
                } content: { ContainerSummary(connection: live.connection) }
            } else if let widget = settings.monitorWidgets.first(where: { $0.id == id }) {
                if id == "processes" && widget.style == .value {
                    TopProcesses(expanded: expanded)
                } else {
                    reading(widget, expanded: expanded)
                }
            }
        }
        if let agent = live.agent {
            AgentControls(agent: agent)
        }
    }

    static func roles(_ sections: [DetailSection]) -> [String: DragRole] {
        ["gpu": .attached, "targets": sections.contains { $0.id == "network" } ? .attached : .fixed, "containers": .fixed]
    }

    private func gpu(_ chart: Chart, expanded: Binding<Bool>) -> some View {
        let title = L("ui-monitor-gpu")
        let meta = live.gpuMeta
        let model = live.gpus.count > 1 ? labelCount(id: "ui-monitor-gpu-count", n: UInt32(live.gpus.count)) : live.gpus.first?.name
        return PanelShell(title: title, meta: meta, supplement: model, monitor: true, expanded: expanded) {
            EmptyView()
        } content: {
            VStack(spacing: 0) {
                AreaChart(
                    chart: chart, height: 56 * CGFloat(theme.metrics.scale), label: title,
                    value: meta, identifier: "monitor-gpu-chart"
                )
                ForEach(Array(live.gpus.enumerated()), id: \.offset) { n, gpu in
                    let text = [gpu.busyText, gpu.vramText].filter { !$0.isEmpty }.joined(separator: " · ")
                    let fraction = gpu.busy.map { Double($0) / 1000 }
                    let level = gpu.level
                    let value = MonitorDisplay.Value(text: text, level: level, fraction: fraction)
                    Self.usage(theme, gpu.name, value, identifier: "monitor-gpu-\(n)")
                        .accessibilityValue(MonitorPanel.spoken("\(gpu.name) \(text)", level))
                }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("monitor-gpu")
    }

    static func headingLevel(_ id: String, _ style: WidgetStyle, _ live: MonitorDisplay.Live) -> MonitorLevel {
        id == "cpu" && style == .line ? live.cpu.level : .normal
    }

    static func isBenching(_ host: HostMonitor?, connection: String) -> Bool {
        host?.usage.connection == connection && host?.benching == true
    }

    private func reading(_ widget: MonitorWidget, expanded: Binding<Bool>) -> some View {
        let id = widget.id
        @Bindable var store = store
        let source = id == "latency" ? app.latency.source(live.connection) : nil
        let target = source?.id != nil
        let item = target ? nil : live.item(for: id)
        let stale = (item?.staleSeconds ?? 0) > 0
        let network = [L("ui-monitor-network"), live.interface].compactMap(\.self).joined(separator: " · ")
        let title = id == "network" ? network : widgetTitle(id: id)
        let meta: String? = switch id {
        case "cpu": live.cpu.text
        case "memory": live.memory.text
        case "disk": live.filesystems.isEmpty ? nil : "\(live.filesystems.count)"
        case "latency": target ? source?.delay?.text : store.host?.usage.latencyText
        default: nil
        }
        let running = id == "cpu" && Self.isBenching(store.host, connection: live.connection)
        let titleHelp: String? = switch id {
        case "swap": L("ui-tip-swap")
        case "load": L("ui-tip-load")
        default: nil
        }
        let current = !stale && item?.failedAt == nil
        let load = id == "cpu" && current ? live.minuteLoad.map { "\(L("ui-monitor-load-minute")) \($0)" } : nil
        let rates = widget.style == .line && (id == "network" || id == "io") && current
        let chartBottom = (target || widget.style == .line) && current &&
            ((id == "cpu" && !coresOpen) || id == "latency" || (id == "io" && live.disks.isEmpty) || (id == "network" && live.others.isEmpty))
        let level = Self.headingLevel(id, widget.style, live)
        let tone = source?.delay?.tone ?? .plain
        return PanelShell(title: title, titleHelp: titleHelp, meta: current ? meta : nil,
                          metaColor: tone != .plain ? tone.color : level == .normal ? nil : MonitorDisplay.color(level), supplement: load,
                          mark: running ? L("ui-bench-running") : nil, monitor: true, chartBottom: chartBottom,
                          inlineTrailing: rates || source != nil, expanded: expanded) {
            if rates {
                let net = id == "network"
                HStack(spacing: 10 * CGFloat(theme.metrics.scale)) {
                    Self.legend(theme, .chartBlue, net ? (L("ui-monitor-down"), live.rx, "monitor-rx-value")
                                                   : (L("ui-monitor-read"), live.read, "monitor-read-value"))
                    Self.legend(theme, .chartTeal, net ? (L("ui-monitor-up"), live.tx, "monitor-tx-value")
                                                   : (L("ui-monitor-write"), live.written, "monitor-written-value"))
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            if let source { LatencySourceMenu(source: source, connection: live.connection) }
            if let item {
                ReadingIndicator(item: item)
            }
            if id == "cpu" {
                Self.cpuHead(cores: $coresOpen)
                    .staleReading(stale)
            }
        } content: {
            if let item, item.failedAt != nil {
                ReadingFailure(item: item, connection: live.connection)
            }
            if item?.failedAt == nil || (id == "disk" && !live.filesystems.isEmpty) {
                VStack(spacing: 0) {
                    switch (id, widget.style) {
                    case ("cpu", .line):
                        AreaChart(
                            chart: live.cpuChart, height: 96 * CGFloat(theme.metrics.scale), label: title,
                            value: live.cpu.text, identifier: "monitor-cpu-chart"
                        )
                    case ("memory", .bar):
                        let memory = MonitorDisplay.Value(text: live.memoryPercent, level: live.memory.level, fraction: live.memory.fraction, alarm: live.memory.alarm)
                        Self.usage(theme, title, memory, identifier: "monitor-memory-value")
                        if let swap = live.swap, !settings.monitorWidgets.contains(where: { $0.id == "swap" }) {
                            Self.usage(theme, L("ui-monitor-swap"), swap, identifier: "monitor-swap-value", help: L("ui-tip-swap"))
                        }
                    case ("network", .line):
                        AreaChart(chart: live.networkChart, height: 88 * CGFloat(theme.metrics.scale), label: title,
                                  value: "\(live.rx) / \(live.tx)", identifier: "monitor-network-chart", axis: live.networkAxis)
                        if !live.others.isEmpty { others($store.otherInterfaces).padding(.horizontal, theme.spacing(2)) }
                    case ("disk", .bar):
                        if live.filesystems.isEmpty { ListRow(text: MonitorDisplay.dash) }
                        Self.filesystems(theme, live.filesystems)
                    case ("io", .line):
                        AreaChart(chart: live.ioChart, height: 88 * CGFloat(theme.metrics.scale), label: title,
                                  value: "\(live.read) / \(live.written)", identifier: "monitor-io-chart", axis: live.ioAxis)
                        ForEach(Array(live.disks.enumerated()), id: \.offset) { n, row in
                            Self.row(theme, row, captions: (L("ui-monitor-read"), L("ui-monitor-write")), identifier: "monitor-disk-\(n)")
                                .padding(.horizontal, theme.spacing(2))
                        }
                    default:
                        WidgetReading(widget: widget, live: live)
                    }
                    if id == "cpu", coresOpen { Self.cores(theme, live.cores).padding(theme.spacing(2)) }
                }
                .staleReading(stale || item?.failedAt != nil)
                if stale, let item, widget.style == .line {
                    Text(RokanCore.staleReading(seconds: item.staleSeconds).stopped)
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .frame(maxWidth: .infinity, alignment: .trailing).padding(.horizontal, theme.spacing(3))
                }
            }
        }
    }

    private func others(_ open: Binding<Bool>) -> some View {
        let captions = (L("ui-monitor-down"), L("ui-monitor-up"))
        let names = live.others.map(\.name).joined(separator: " · ")
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                open.wrappedValue.toggle()
            } label: {
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: open.wrappedValue ? .caretDown : .caretRight).glyph(theme.spacing(2)).accessibilityHidden(true)
                    Text(L("ui-monitor-other-interfaces")).monitorText(theme.font(.small), L("ui-monitor-other-interfaces")).fixedSize()
                    Spacer(minLength: 0)
                    Text(names).lineLimit(1).truncationMode(.middle).monitorText(theme.font(.small), names).rokanTooltip(names, when: .truncated)
                    let count = labelCount(id: "ui-monitor-interface-count", n: UInt32(live.others.count))
                    Text(count).monitorText(theme.font(.small), count).fixedSize()
                }
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textTertiary))
                .frame(minHeight: 24 * CGFloat(theme.metrics.scale))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(L(open.wrappedValue ? "ui-group-collapse" : "ui-group-expand"))
            .accessibilityIdentifier("monitor-other-interfaces")
            if open.wrappedValue {
                ForEach(Array(live.others.enumerated()), id: \.offset) { n, row in
                    Self.row(theme, row, captions: captions, identifier: "monitor-other-interface-\(n)")
                }
            }
        }
    }

    static func range(_ theme: Theme, _ tier: Binding<MonitorTier>) -> some View {
        let tiers: [(MonitorTier, String, String)] = [
            (.live, "live", L("ui-monitor-range-live")), (.hour, "hour", L("ui-monitor-range-hour")),
            (.day, "day", L("ui-monitor-range-day")),
        ]
        let selected = tiers.first { $0.0 == tier.wrappedValue } ?? tiers[0]
        return MenuButton(
            labelID: "ui-monitor-range", value: selected.2, identifier: "monitor-range",
            choices: tiers.map { Choice(value: $1, title: $2, identifier: "monitor-range-\($1)") },
            selected: selected.1, pick: { picked in
                if let value = tiers.first(where: { $0.1 == picked })?.0 { tier.wrappedValue = value }
            }
        ) { _ in
            HStack(spacing: theme.spacing(0)) {
                Text(selected.2)
                Image(icon: .caretDown).glyph(CGFloat(theme.metrics.count)).accessibilityHidden(true)
            }
            .font(Font(theme.font(.small)))
            .frame(height: CGFloat(theme.metrics.h24))
            .contentShape(Rectangle())
        }
        .fixedSize()
    }

    static func cores(_ theme: Theme, _ cores: [MonitorCore]) -> some View {
        ViewThatFits(in: .horizontal) {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                ForEach(Array(stride(from: 0, to: cores.count, by: 2)), id: \.self) { n in
                    HStack(spacing: theme.spacing(3)) {
                        core(theme, cores[n])
                        if n + 1 < cores.count {
                            core(theme, cores[n + 1])
                        } else {
                            Color.clear.frame(maxWidth: .infinity, maxHeight: 0)
                        }
                    }
                }
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                ForEach(cores, id: \.id) { core(theme, $0) }
            }
        }
    }

    private static func core(_ theme: Theme, _ core: MonitorCore) -> some View {
        let label = labelCount(id: "ui-monitor-core", n: core.id)
        return HStack(spacing: theme.spacing(1)) {
            Text(verbatim: label).monitorText(theme.font(.small), label).foregroundStyle(theme.color(.textTertiary)).fixedSize()
            Bar(fraction: Double(core.permille) / 1000, color: .textSecondary, height: theme.spacing(1) * 3 / 4)
                .frame(minWidth: theme.spacing(4))
            Text(verbatim: core.percentText).monitorText(theme.font(.small))
                .foregroundStyle(theme.color(.textSecondary)).fixedSize()
        }
        .font(Font(theme.font(.small)))
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(label)
        .accessibilityValue(core.percentText)
        .accessibilityAddTraits(.isStaticText)
        .accessibilityIdentifier("monitor-core-\(core.id)")
    }

    static func cpuHead(cores: Binding<Bool>) -> some View {
        Button(L("ui-monitor-cores")) { cores.wrappedValue.toggle() }
            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact, on: cores.wrappedValue))
            .accessibilityAddTraits(cores.wrappedValue ? .isSelected : [])
            .accessibilityIdentifier("monitor-cores")
            .fixedSize()
    }

    static func usage(
        _ theme: Theme, _ title: String, _ value: MonitorDisplay.Value, identifier: String, help: String? = nil
    ) -> some View {
        let level = value.level
        return HStack(spacing: theme.spacing(1)) {
            Text(title).lineLimit(1).truncationMode(.middle).monitorText(theme.font(.small), title).foregroundStyle(theme.color(.textSecondary))
            Spacer(minLength: 0)
            Text(value.text).lineLimit(1).minimumScaleFactor(0.8).monitorText(theme.font(.small), value.text)
                .layoutPriority(1)
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(MonitorDisplay.color(level)))
        .padding(.horizontal, theme.spacing(2))
        .frame(height: 24 * CGFloat(theme.metrics.scale))
        .background {
            GeometryReader { geo in
                let fill: ThemeColorName = level == .alert ? .statusAlert : level == .high ? .statusWarn : .chartBlue
                theme.color(fill).opacity(0.12)
                    .frame(width: geo.size.width * (value.fraction ?? 0))
                    .padding(.vertical, CGFloat(theme.metrics.scale))
            }
        }
        .rokanTooltip([help, MonitorPanel.levelHelp(value)].compactMap { $0 }.joined(separator: "\n"))
        .accessibilityElement(children: .combine)
        .accessibilityValue(MonitorPanel.spoken(value.text, level))
        .accessibilityIdentifier(identifier)
    }

    static func filesystems(_ theme: Theme, _ disks: [MonitorDisplay.Disk]) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(disks.enumerated()), id: \.offset) { n, disk in
                usage(theme, disk.path, .init(text: disk.share, level: disk.level, fraction: disk.fraction),
                      identifier: "monitor-filesystem-\(n)",
                      help: "\(disk.path)  \(disk.share) · \(disk.usage) · \(L("ui-monitor-available")) \(disk.available)")
                    .modifier(FilesystemElement(disk: disk, n: n))
            }
        }
    }

    private static func captioned(
        _ theme: Theme, _ caption: String, _ value: String, tint: ThemeColorName = .textSecondary
    ) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Text(caption).monitorText(theme.font(.small), caption).foregroundStyle(theme.color(tint)).fixedSize()
            Text(verbatim: value).monitorText(theme.font(.small)).fixedSize()
        }
    }

    private static func legend(_ theme: Theme, _ color: ThemeColorName, _ reading: (label: String, text: String, id: String)) -> some View {
        let scale = CGFloat(theme.metrics.scale)
        let text = "\(reading.label) \(reading.text)"
        return HStack(spacing: 5 * scale) {
            Rectangle().fill(theme.color(color)).frame(width: 8 * scale, height: 2 * scale)
            Text(verbatim: text).numeric().minimumScaleFactor(0.8)
                .monitorText(theme.font(.small), text)
                .foregroundStyle(theme.color(.textSecondary))
                .rokanTooltip(text, when: .truncated)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(reading.label)
        .accessibilityValue(reading.text)
        .accessibilityAddTraits(.isStaticText)
        .accessibilityIdentifier(reading.id)
    }

    static func row(
        _ theme: Theme, _ row: MonitorDisplay.Rate, captions: (first: String, second: String), identifier: String
    ) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: theme.spacing(2)) {
                name(theme, row.name)
                Spacer(minLength: theme.spacing(2))
                Text(verbatim: row.first).monitorText(theme.font(.small)).fixedSize()
                Text(verbatim: row.second).monitorText(theme.font(.small)).fixedSize()
            }
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                name(theme, row.name)
                captioned(theme, captions.first, row.first)
                captioned(theme, captions.second, row.second, tint: .statusInfo)
            }
        }
        .font(Font(theme.font(.small))).numeric()
        .lineLimit(1)
        .foregroundStyle(theme.color(.text))
        .frame(minHeight: 24 * CGFloat(theme.metrics.scale))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.name)
        .accessibilityValue("\(row.first), \(row.second)")
        .accessibilityAddTraits(.isStaticText)
        .accessibilityIdentifier(identifier)
    }

    private static func name(_ theme: Theme, _ text: String) -> some View {
        Text(verbatim: text).truncationMode(.middle).monitorText(theme.font(.small), text).foregroundStyle(theme.color(.textSecondary))
    }
}

struct TopProcesses: View {
    let expanded: Binding<Bool>
    @Environment(ProcessesStore.self) private var processes
    @Environment(\.lastOpenDetail) private var lastOpen
    @Environment(SettingsStore.self) private var settings

    static func rowCount(height: CGFloat, scale: CGFloat) -> Int {
        max(0, Int(height / (22 * scale)) - 1)
    }

    static func title(_ snapshot: ProcessesSnapshot) -> String? {
        snapshot.columns.first { $0.id == snapshot.sort.column }.map { L("ui-monitor-processes-by", ["column": $0.title]) }
    }

    var body: some View {
        let snapshot = processes.snapshot
        PanelShell(title: L("ui-panel-processes"), meta: Self.title(snapshot), supplement: String(snapshot.total),
                   monitor: true, expanded: expanded, expansionRows: lastOpen ? processes.rows.count : min(6, processes.rows.count)) {} content: {
            if lastOpen {
                let scale = CGFloat(settings.theme.metrics.scale)
                GeometryReader { geometry in
                    let count = Self.rowCount(height: geometry.size.height, scale: scale)
                    ProcessSummary(rows: processes.rows.prefix(count), identifier: "monitor-process")
                }
                .frame(minHeight: 44 * scale)
            } else {
                ProcessSummary(rows: processes.rows.prefix(6), identifier: "monitor-process")
            }
        }
    }
}

struct ProcessSummary: View {
    let rows: ArraySlice<ProcessRow>
    let identifier: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        let font = Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .regular)
        VStack(spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                Text(L("processes-column-name")).monitorText(font, L("processes-column-name")).frame(maxWidth: .infinity, alignment: .leading)
                Text(L("processes-column-cpu")).monitorText(font).frame(width: 64 * scale, alignment: .trailing)
                Text(L("processes-column-memory")).monitorText(font, L("processes-column-memory")).frame(width: 72 * scale, alignment: .trailing)
            }
            .foregroundStyle(theme.color(.textTertiary))
            .frame(height: 22 * scale)
            .modifier(ExpansionRow(index: 0))
            ForEach(Array(rows.enumerated()), id: \.element.id) { n, process in
                HStack(spacing: theme.spacing(1)) {
                    Text(verbatim: process.name)
                        .foregroundStyle(theme.color(.textSecondary))
                        .truncationMode(.middle)
                        .monitorText(theme.font(.small), process.name)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    usage(process.cpu, process.cpuPermille, process.cpuLevel, width: 64 * scale)
                    usage(process.memory, process.memoryPermille.map(UInt32.init), process.memoryLevel, width: 72 * scale)
                }
                .frame(height: 22 * scale)
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("\(identifier)-\(n)")
                .modifier(ExpansionRow(index: n + 1))
            }
        }
        .lineLimit(1)
        .font(Font(theme.font(.small)))
        .padding(.horizontal, theme.spacing(3))
    }

    private func usage(_ value: String, _ permille: UInt32?, _ level: MonitorLevel, width: CGFloat) -> some View {
        let theme = settings.theme
        return Text(verbatim: value)
            .numeric()
            .foregroundStyle(theme.color(.text))
            .minimumScaleFactor(0.8)
            .monitorText(theme.font(.small))
            .padding(.horizontal, theme.spacing(0))
            .frame(width: width, alignment: .trailing)
            .background(alignment: .leading) {
                if let fill = ProcessUsageCell.fill(permille, level, theme: theme) {
                    RoundedRectangle(cornerRadius: fill.radius)
                        .fill(Color(nsColor: fill.color))
                        .frame(width: width * fill.fraction, height: theme.spacing(4))
                }
            }
    }
}

struct Bar: View {
    let fraction: Double?
    let color: ThemeColorName
    let height: CGFloat
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Capsule()
            .fill(theme.color(.track))
            .overlay(alignment: .leading) {
                GeometryReader { geometry in
                    Capsule()
                        .fill(theme.color(color))
                        .frame(width: geometry.size.width * (fraction ?? 0))
                }
            }
            .frame(height: height)
            .accessibilityHidden(true)
    }
}

private struct FilesystemElement: ViewModifier {
    let disk: MonitorDisplay.Disk
    let n: Int

    func body(content: Content) -> some View {
        content
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(disk.path)
            .accessibilityValue(MonitorPanel.spoken("\(disk.used), \(disk.available), \(disk.usage)", disk.level))
            .accessibilityAddTraits(.isStaticText)
            .accessibilityIdentifier("monitor-filesystem-\(n)")
    }
}
