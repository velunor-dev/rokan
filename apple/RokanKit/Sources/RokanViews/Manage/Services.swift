// The services of Windows are only listed. The core selects none of them, so the list keeps the row that is browsed.
import RokanCore
import RokanKit
import SwiftUI

struct ManageRow<ID: Hashable, Content: View, Actions: View>: View {
    let id: ID
    let current: Bool
    var persistent = false
    let select: () -> Void
    @ViewBuilder let content: () -> Content
    @ViewBuilder let actions: () -> Actions
    @Environment(SettingsStore.self) private var settings
    @State private var hovered = false
    @FocusState private var focused: Bool

    var body: some View {
        let theme = settings.theme
        let show = current || hovered || focused || persistent
        HStack(spacing: 0) {
            Button(action: select) {
                content().frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
            }.buttonStyle(.plain).accessibilityAddTraits(current ? .isSelected : [])
            HStack(spacing: 0, content: actions)
                .frame(width: CGFloat(theme.metrics.h28 * 3), alignment: .trailing)
                .rowActions(show)
        }
        .focused($focused)
        .padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h32)).lineLimit(1)
        .background(current ? theme.color(.selectionRow) : hovered ? theme.color(.hoverRow) : .clear)
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
        .onHover { hovered = $0 }.id(id)
    }
}

struct ServiceTable: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    @State private var search = ""
    @State private var filter = 0
    @State private var collapsed = Set<ManageScope>()
    @State private var browsed: Service?
    private var theme: Theme { settings.theme }
    private var current: Service? { store.readOnlyServices ? browsed : store.selected }

    private func select(_ row: Service) {
        if store.readOnlyServices { browsed = row } else { store.select(row) }
    }

    var body: some View {
        let rows = store.services
        let view = serviceView(rows: rows, filter: [ServiceFilter.all, .running, .failed][filter],
                               search: search, collapsed: Array(collapsed), userIssue: store.userIssue != nil)
        let titles = [L("ui-manage-all"), L("ui-manage-running"), L("ui-manage-failed")]
        ManageToolbar {
            SegControl(labelID: "ui-panel-filter", choices: titles.indices.map {
                Choice(value: $0, title: titles[$0], identifier: "manage-filter-\($0)", detail: String(view.counts[$0]))
            }, selected: filter, size: .compact) { filter = $0 }.fixedSize()
        } actions: {
            ManageSearch(key: "ui-manage-search-services", text: $search)
        }
        columns(nil).padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h28))
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(view.groups, id: \.scope) { group in
                        section(group.scope, group.rows.map { rows[Int($0)] })
                    }
                    if view.groups.allSatisfy({ $0.rows.isEmpty }) {
                        EmptyResults(page: "manage-services", filtered: filter != 0 || !search.isEmpty) {
                            search = ""
                            filter = 0
                        }
                    }
                }
            }
            .onMoveCommand { direction in
                let order = view.order.map { rows[Int($0)] }
                let next = current.map { order.neighbour(of: $0, moving: direction, vertical: true) } ?? (store.readOnlyServices ? order.first : nil)
                if let row = next {
                    select(row)
                    proxy.scrollTo(row)
                }
            }
        }
    }

    @ViewBuilder private func section(_ scope: ManageScope, _ rows: [Service]) -> some View {
        let user = hosts.hosts.row(id: store.snapshot.connection)?.user ?? ""
        let title = scope == .system ? L("ui-manage-system-services") : L("ui-manage-user-services") + " " + user
        PanelShell(title: title, meta: String(rows.count), embedded: true, expanded: Binding(
            get: { !collapsed.contains(scope) },
            set: { if $0 { collapsed.remove(scope) } else { collapsed.insert(scope) } }
        ), expansionRows: rows.count) {} content: {
            LazyVStack(spacing: 0) {
                if scope == .user, let error = store.userIssue {
                    ListRow(text: error.message).modifier(ExpansionRow(index: 0))
                }
                ForEach(rows.indexed, id: \.element.unit) { index, row in
                    ManageRow(id: row, current: row == current, persistent: row.active == "failed",
                              select: { select(row) }) {
                        columns(row)
                    } actions: {
                        if store.readOnlyServices {
                            EmptyView()
                        } else if row.active == "active" {
                            action(row, .restart)
                            action(row, .stop)
                        } else {
                            Button { store.request(row, .start) } label: { Label(L("manage-start"), icon: ServiceMenu.icon(.start)) }
                                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).disabled(store.refused(row, .start))
                        }
                        if !store.readOnlyServices { ServiceMenu(row: row) }
                    }
                    .modifier(ExpansionRow(index: index))
                }
            }.background(theme.color(.background))
        }
    }

    private func action(_ row: Service, _ action: ServiceAction) -> some View {
        IconButton(symbol: ServiceMenu.icon(action), label: action.title + " " + row.unit, size: .inline) {
            store.request(row, action)
        }.disabled(store.refused(row, action))
    }

    private func columns(_ row: Service?) -> some View {
        HStack(spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                if let row { StatusDot(state: DotState(serviceDot(service: row))).accessibilityHidden(true) }
                Text(row?.unit ?? L("ui-manage-name")).truncationMode(.middle)
                .rokanTooltip(row?.unit ?? "", when: .truncated)
            }.frame(width: CGFloat(theme.metrics.h28 * 8), alignment: .leading)
            Text(row.map(serviceStatus) ?? L("ui-manage-status"))
                .foregroundStyle(theme.color(row?.active == "failed" ? .textAlert : row == nil ? .textTertiary : .text))
                .frame(width: CGFloat(theme.metrics.h44 * 2), alignment: .leading)
            Text(row.map(serviceStartup) ?? L("ui-manage-startup")).rokanTooltip(row?.unitFileState == "static" ? L("ui-tip-unit-static") : "")
                .frame(width: CGFloat(theme.metrics.h44 * 2), alignment: .leading)
            Text(row?.description ?? L("ui-manage-description")).rokanTooltip(row?.description ?? "", when: .truncated)
                .frame(maxWidth: .infinity, alignment: .leading)
            if row == nil { Spacer().frame(width: CGFloat(theme.metrics.h28 * 3)) }
        }.lineLimit(1).font(Font(theme.font(row == nil ? .small : .body)))
            .foregroundStyle(theme.color(row == nil ? .textTertiary : .text))
    }
}

struct ServiceMenu: View {
    let row: Service
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        RokanMenu(title: row.unit) {
            if row.active != "active" { item(.start) }
            item(.restart)
            if row.active == "active" { item(.reload) }
            if row.unitFileState == "disabled" { item(.enable) }
            MenuEntry.separator
            if row.unitFileState == "enabled" { item(.disable) }
            if row.active == "active" { item(.stop) }
        } label: {
            Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall)).accessibilityLabel(L("ui-more") + " " + row.unit)
        }.fixedSize()
    }

    static func icon(_ action: ServiceAction) -> Icon {
        switch action {
        case .start: .play
        case .stop: .stop
        case .restart: .arrowClockwise
        case .reload: .arrowCounterClockwise
        case .enable, .disable: .power
        }
    }

    private func item(_ action: ServiceAction) -> MenuEntry {
        MenuEntry(title: action.title + ([.restart, .disable, .stop].contains(action) ? "…" : ""), icon: Self.icon(action),
                  enabled: !store.refused(row, action), danger: action == .stop || action == .disable) {
            store.request(row, action)
        }
    }
}

struct ServiceInspector: View {
    @State private var startup = PickStatus()
    let row: Service
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }
    @State private var status = true
    @State private var recent = true

    var body: some View {
        if row.active == "active" {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Button { request(.restart) } label: { Label(L("manage-restart") + "…", icon: .arrowClockwise) }
                    .disabled(store.refused(row, .restart))
                Button(L("manage-reload")) { request(.reload) }.disabled(store.refused(row, .reload))
                Spacer()
            }.buttonStyle(RokanButtonStyle(kind: .secondary))
        }
        PanelShell(title: L("ui-manage-status"), embedded: true, expanded: $status) {} content: {
            VStack(spacing: 0) {
                line("ui-manage-status", "\(serviceStatus(service: row)) · \(row.active) (\(row.sub))")
                if let d = store.detail {
                    Self.processLine([d.mainPid.map(String.init), d.command].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                    line("ui-manage-started", d.started.map { manageStarted(stamp: $0, now: store.nowSeconds) } ?? "")
                    line("ui-manage-memory", d.memory.map { bytes(n: $0) } ?? "")
                    line("ui-manage-unit-file", d.fragmentPath)
                }
                if ["enabled", "disabled"].contains(row.unitFileState) {
                    HStack {
                        Text(L("ui-manage-startup")).foregroundStyle(theme.color(.textTertiary))
                        Spacer()
                        Toggle(L("ui-manage-startup"), isOn: Binding(get: { startup.value(row.unitFileState == "enabled") }, set: { enabled in
                            let work = store.request(row, enabled ? .enable : .disable)
                            startup.run(pending: enabled) { await store.wait(work) }
                        }))
                        .id(row.unit)
                        .toggleStyle(RokanToggle()).disabled(store.refused(row, .enable))
                    }.frame(height: CGFloat(theme.metrics.h28))
                } else { line("ui-manage-startup", serviceStartup(service: row)).rokanTooltip(row.unitFileState == "static" ? L("ui-tip-unit-static") : "") }
            }.padding(.horizontal, theme.spacing(3))
        }
        let logs = store.detail?.recent ?? []
        PanelShell(title: L("ui-manage-recent"), meta: String(logs.count), embedded: true, expanded: $recent, expansionRows: logs.count) {
            Button { store.showServiceLogs(row) } label: { Label(L("ui-manage-view-logs"), icon: .arrowRight) }.buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                if let error = store.detail?.recentError {
                    ErrorText(text: L("ui-manage-load-error") + " · " + error.message)
                }
                ForEach(logs.indices, id: \.self) { i in
                    JournalLine(entry: logs[i], compact: true).modifier(ExpansionRow(index: i))
                }
            }.padding(.horizontal, theme.spacing(3)).textSelection(.enabled)
        }
    }

    static func processLine(_ value: String) -> KeyValueLine {
        KeyValueLine(title: L("ui-manage-main-process"), value: value.isEmpty ? MonitorDisplay.dash : value,
                     mono: true, identifier: "ui-manage-main-process", truncation: .tail)
    }

    private func line(_ key: String, _ value: String) -> some View {
        KeyValueLine(title: L(key), value: value.isEmpty ? MonitorDisplay.dash : value, mono: true, identifier: key)
    }

    private func request(_ action: ServiceAction) {
        store.request(row, action)
    }
}

struct ServiceConfirmation: View {
    let request: ManageStore.Confirmation
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let unit = request.service.unit
        let keys = switch request.action {
        case .restart: ("ui-manage-restart-title", "ui-manage-restart-note", "ui-manage-restart-service")
        case .disable: ("ui-manage-disable-title", "ui-manage-disable-note", "ui-manage-disable-service")
        default: ("ui-manage-stop-title", unit == "nginx.service" ? "ui-manage-nginx-note" : "ui-manage-stop-note", "ui-manage-stop-service")
        }
        let note = request.disconnect && request.action == .stop
            ? L("ui-manage-ssh-stop-note", ["name": store.snapshot.name]) : L(keys.1)
        ConfirmDialog(
            title: L(keys.0, ["unit": unit]), description: note, action: L(keys.2), danger: true,
            identifier: "manage-confirm", detail: request.disconnect ? AnyView(
                Label(L("ui-manage-disconnect-warning"), icon: .warning)
                    .foregroundStyle(settings.theme.color(.textAlert))
            ) : nil, cancel: { store.answer(request, false) }, confirm: { store.answer(request, true) }
        )
    }
}
