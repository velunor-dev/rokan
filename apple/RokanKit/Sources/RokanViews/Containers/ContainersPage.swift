import RokanCore
import RokanKit
import SwiftUI

extension RokanCore.Tab {
    @MainActor var title: String {
        switch self {
        case .containers: L("ui-nav-containers")
        case .images: L("ui-container-images")
        case .volumes: L("ui-container-volumes")
        case .networks: L("ui-container-networks")
        }
    }
}

struct ContainersPage: View {
    @State private var hidden: [RokanCore.Tab: Set<Int>] = [:]
    static let tabs: [RokanCore.Tab] = [.containers, .images, .volumes, .networks]
    @Environment(ContainersStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let targets = hosts.commandTargets()
        let state = store.snapshot
        let theme = settings.theme
        VStack(spacing: 0) {
            ContainerToolbar(host: targets.first { $0.id == store.host }.map(store.hostName) ?? "")
            if let error = state.error {
                PanelHeader {
                    ErrorText(text: error).rokanTooltip(error, when: .truncated)
                    Spacer()
                    IconButton(symbol: .x, label: L("ui-close"), size: .inline) { store.setError(nil, version: state.disclosureVersion) }
                }
            }
            Group {
                if state.status == .ready || (state.status == .empty && state.tab != .containers) {
                    ContainerTable(hidden: Binding { hidden[state.tab] ?? [] } set: { hidden[state.tab] = $0 })
                } else {
                    ContainerStateView()
                }
            }
            .modifier(ContentEntrance(id: state.tab))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(theme.color(.background))
    }
}

struct ContainerPresentation: ViewModifier {
    @Environment(ContainersStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SessionsStore.self) private var sessions
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app

    func body(content: Content) -> some View {
        @Bindable var store = store
        let active = app.page == .containers && !app.lock.locked
        let ids = active ? hosts.commandTargets().map(\.id) : []
        content
            .onChange(of: window.visible, initial: true) { _, visible in store.setVisible(visible) }
            .onChange(of: ids, initial: true) { _, ids in
                if !ids.isEmpty { store.watchDefault() } else if store.snapshot.status != .idle { store.unwatch() }
            }
            .onChange(of: store.snapshot.enterReady, initial: true) { _, ready in
                guard ready, let job = store.takeEnter() else { return }
                Task { if await store.finishEntry(job, sessions: sessions) { app.navigate(to: .terminal) } }
            }
            .onDisappear { store.unwatch() }
            .sheet(item: $store.pending) { request in ContainerConfirmationSheet(request: request) }
            .sheet(item: $store.sheet) { sheet in
                switch sheet {
                case .volume: ContainerResourceSheet(network: false)
                case .network: ContainerResourceSheet(network: true)
                case .run: ContainerRunSheet(image: store.snapshot.image).dropdownHost()
                case .pull: ContainerPullSheet(image: store.pull.running ? store.pull.image : store.snapshot.image)
                }
            }
    }
}

private struct ContainerToolbar: View {
    let host: String
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let state = store.snapshot
        let theme = settings.theme
        let counts = [store.rows.count] + state.counts.map(Int.init)
        let choices = ContainersPage.tabs.enumerated().map { index, tab in
            Choice(value: tab, title: tab.title, identifier: "container-tab-\(tab)",
                   detail: [.ready, .empty].contains(state.status) && counts.indices.contains(index) ? String(counts[index]) : nil)
        }
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Text(host).font(Font(theme.font(.body, weight: .semibold))).rokanTooltip(host, when: .truncated)
            NavTabs(panel: true, choices: choices, selected: state.tab, pick: store.changeTab)
                .fixedSize()
            Spacer(minLength: 0)
            if state.status == .ready || state.status == .empty {
                if state.tab == .volumes || state.tab == .networks {
                    let network = state.tab == .networks
                    Button { store.present(network ? .network : .volume) } label: {
                        Label(L(network ? "containers-create-network" : "containers-create-volume"), icon: .plus)
                    }.buttonStyle(RokanButtonStyle(kind: .secondary))
                } else {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: theme.spacing(1)) { ContainerCreateButtons() }.fixedSize()
                        HStack(spacing: 0) {
                            IconButton(symbol: .arrowDown, label: L("containers-pull")) { store.present(.pull) }
                            if state.tab == .containers { IconButton(symbol: .plus, label: L("containers-run")) { store.present(.run) } }
                        }
                    }
                }
                if state.estimating { Spinner() }
                RokanMenu {
                    if state.tab == .images {
                        MenuEntry.header(L("ui-container-cleanup"))
                        MenuEntry(title: L("ui-container-prune"), icon: .trash,
                                  enabled: store.images.contains { $0.image.dangling && $0.disabledReason == nil }, danger: true) {
                            store.request("", .pruneImages)
                        }
                    }
                    MenuEntry(title: L("containers-prune-system") + "…", icon: .trash, enabled: !state.estimating, danger: true) {
                        store.requestSystemPrune()
                    }
                } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more")) }
                .fixedSize()
                IconButton(symbol: .arrowClockwise, label: L("ui-files-refresh"), animateIcon: true) { store.refreshList() }
            }
        }
    }
}

private struct ContainerCreateButtons: View {
    @Environment(ContainersStore.self) private var store

    var body: some View {
        Button { store.present(.pull) } label: {
            Label(store.pull.running ? L("ui-container-pulling") : L("containers-pull"), icon: .arrowDown)
        }.buttonStyle(RokanButtonStyle(kind: .secondary))
        if store.snapshot.tab == .containers {
            Button { store.present(.run) } label: {
                Label(L("containers-run"), icon: .plus)
            }.buttonStyle(RokanButtonStyle(kind: .secondary))
        }
    }
}

private struct ContainerStateView: View {
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    private var host: String {
        hosts.commandTargets().first { $0.id == store.snapshot.connection }.map(store.hostName) ?? ""
    }
    private var offline: Bool {
        store.snapshot.status == .connectionFailed && !store.snapshot.interactive && hosts.hosts.row(id: store.snapshot.connection)?.status == .idle
    }
    private var user: String {
        #if canImport(RokanMock)
        if !store.sampleHosts.isEmpty { return "deploy" }
        #endif
        return hosts.hosts.row(id: store.snapshot.connection)?.user ?? "$USER"
    }
    @Environment(\.pasteboard) private var clipboard
    @Environment(\.urlOpener) private var opener

    var body: some View {
        let state = store.snapshot
        let theme = settings.theme
        Group {
            if state.status == .loading || state.status == .connecting {
                VStack(alignment: .leading, spacing: theme.spacing(4)) {
                    Text(L("containers-loading"))
                    ForEach(0..<5, id: \.self) { _ in
                        HStack(spacing: theme.spacing(3)) {
                            ForEach([2, 4, 1], id: \.self) { width in
                                RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusBar))
                                    .fill(theme.color(.hoverRow))
                                    .frame(width: CGFloat(theme.metrics.h44) * CGFloat(width), height: theme.spacing(2))
                            }
                        }
                    }.accessibilityHidden(true)
                }
            } else {
                VStack(spacing: theme.spacing(2)) {
                    Image(icon: state.status == .permissionDenied ? .lock : .package)
                        .glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.icon))
                        .accessibilityLabel(state.status == .permissionDenied ? L("ui-container-denied") : title)
                    Text(title).font(Font(theme.font(.title, weight: .bold))).foregroundStyle(theme.color(.textEmphasis))
                    if offline {
                        let when = hosts.hosts.row(id: state.connection)?.lastUsed ?? ""
                        Text(when.isEmpty ? L("ui-container-connect") : L("ui-container-last", ["when": when]))
                    } else if state.status == .permissionDenied {
                        Text(L("ui-container-denied-hint", ["user": user]))
                    } else if !state.message.isEmpty && state.message != title { Text(state.message) }
                    if let command = containerFix(status: state.status, user: user) {
                        HStack {
                            Text(command).font(Font(theme.font(.mono))).textSelection(.enabled)
                            Spacer()
                            IconButton(symbol: .copy, label: L("ui-menu-copy")) { clipboard.copy(command) }
                        }.padding(theme.spacing(1)).background(theme.color(.field))
                    }
                    HStack(spacing: theme.spacing(2)) {
                        switch state.status {
                        case .empty:
                            Text(L("ui-container-empty-hint"))
                        case .notInstalled:
                            Button(L("ui-container-install")) {
                                if let url = URL(string: "https://docs.docker.com/engine/install/") { _ = opener.open(url) }
                            }
                        default: EmptyView()
                        }
                        if [.permissionDenied, .notInstalled, .daemonDown, .connectionFailed].contains(state.status) {
                            Button(L(offline ? "ui-host-action-connect" : state.status == .connectionFailed ? "ui-retry" : "ui-container-check")) { store.retry() }
                        }
                    }.buttonStyle(RokanButtonStyle(kind: .secondary))
                    if state.status == .empty { HStack { ContainerCreateButtons() } }
                }
                .frame(maxWidth: CGFloat(theme.metrics.sheetWidth) * 0.75)
            }
        }
        .foregroundStyle(theme.color(.textSecondary)).multilineTextAlignment(.center)
        .padding(theme.spacing(6))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var title: String {
        switch store.snapshot.status {
        case .idle: L("ui-container-choose")
        case .empty: L("ui-container-empty")
        case .notInstalled: L("ui-container-missing", ["host": host])
        case .permissionDenied: L("ui-container-denied-user", ["user": user])
        case .daemonDown: L("ui-container-down")
        case .connectionFailed: offline ? L("ui-container-offline", ["host": host]) : L("ui-container-failed")
        default: store.snapshot.message
        }
    }
}

struct ContainerSidebar: View {
    private var commands = ContainerCommands()
    @Environment(ContainersStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls
    @State private var filter = ""
    @State private var expanded = true
    private var targets: [BatchTarget] {
        let all = hosts.commandTargets()
        #if canImport(RokanMock)
        if !store.sampleHosts.isEmpty { return all.filter { store.sampleHosts[$0.id] != nil }.sorted { $0.id < $1.id } }
        #endif
        return all
    }

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                TextInput("ui-sidebar-filter", text: $filter, identifier: "container-host-filter", placeholder: L("ui-sidebar-filter"), showsLabel: false)
                dockControls
            }.dockMoves()
            ScrollView {
                VStack(spacing: 0) {
                    SectionTitle(titleID: "ui-panel-hosts")
                    ForEach(targets.filter { filter.isEmpty || textMatches(haystack: store.hostName($0), query: filter)
                        || textMatches(haystack: $0.address, query: filter) }, id: \.id) { host in
                        let current = host.id == store.host
                        Button {
                            if !current || store.snapshot.status == .connectionFailed { store.watch(host.id, interactive: true) }
                        } label: {
                            ListRow(state: host.connected || (current && store.snapshot.status == .ready) ? .ok : .offline,
                                    text: store.hostName(host), meta: current ? String(store.rows.count) : nil, compactMeta: true)
                        }
                        .buttonStyle(.plain)
                        .background {
                            if current { Rectangle().fill(theme.color(.selectionNav)).raised(.selected, radius: 0) }
                        }
                        .accessibilityAddTraits(current ? .isSelected : [])
                        .accessibilityIdentifier("container-host-\(host.id)")
                    }
                }
                .overlayScrollers(fade: .background)
                Button { expanded.toggle() } label: {
                    SectionTitle(titleID: "ui-container-projects") {
                        if !expanded { Image(icon: .caretRight).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true) }
                    }.contentShape(Rectangle())
                }.buttonStyle(.plain)
                .accessibilityValue(L(expanded ? "ui-group-collapse" : "ui-group-expand"))
                if expanded {
                    if store.snapshot.compose == nil && store.snapshot.status == .ready { ListRow(text: L("containers-no-compose")) }
                    ForEach(store.snapshot.projects, id: \.name) { project in
                        let rows = store.rows.filter { $0.project == project.name }
                        let issue = store.composeIssue(project.name)
                        Button {
                            if let row = rows.first { store.show(store.snapshot.connection, id: row.id) }
                        } label: {
                            ListRow(symbol: .stack, text: project.name, meta: String(rows.count),
                                    help: issue, visibility: issue == nil ? .truncated : .always, compactMeta: true)
                        }.buttonStyle(.plain).rokanContextMenu(project.name) { commands.project(project.name) }
                        }
                }
            }
        }
    }
}

struct ContainerSummary: View {
    let connection: String
    var showUptime = false
    @Environment(MonitorStore.self) private var monitor
    @Environment(AppModel.self) private var app
    @Environment(ContainersStore.self) private var store

    var body: some View {
        let rows = monitor.connection == connection ? monitor.host?.containers ?? [] : []
        if rows.isEmpty { ListRow(text: MonitorDisplay.dash) }
        ForEach(rows.indexed, id: \.element.id) { index, row in
            Button {
                store.show(connection, id: row.id)
                app.navigate(to: .containers)
            } label: {
                ListRow(state: row.running ? .ok : .offline, text: row.name, meta: showUptime ? row.standing : row.load)
            }.buttonStyle(.plain)
            .modifier(ExpansionRow(index: index))
        }
    }
}
