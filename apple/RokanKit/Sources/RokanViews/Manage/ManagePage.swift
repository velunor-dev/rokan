// The compact sidebar keeps its size at every interface scale and density, like the rail it stands in.
import RokanCore
import RokanKit
import SwiftUI

extension ManageStore.Section {
    @MainActor var title: String {
        switch self {
        case .services: L("ui-manage-services")
        case .cron: L("ui-manage-cron")
        case .logs: L("ui-manage-logs")
        case .firewall: L("ui-fw")
        case .security: L("ui-sec-title")
        case .sites: L("ui-sites")
        case .certs: L("ui-certs")
        case .plugins: L("plugin-view-section")
        }
    }

    var symbol: Icon {
        switch self {
        case .services: .power
        case .cron: .clock
        case .logs: .textAlignLeft
        case .firewall: .shield
        case .security: .shieldCheck
        case .sites: .globe
        case .certs: .sealCheck
        case .plugins: .puzzle
        }
    }
}

struct ManagePresentation: ViewModifier {
    @Environment(ManageStore.self) private var store
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(SessionsStore.self) private var sessions
    @Environment(WindowState.self) private var window
    @State private var lastHost: String?

    func body(content: Content) -> some View {
        @Bindable var store = store
        let pluginDialog = store.plugins.dialog
        let active = app.page == .manage && !app.lock.locked
        let targets = active ? hosts.commandTargets() : []
        let ids = targets.map(\.id)
        content
            .onChange(of: ids + [store.jump?.host ?? ""], initial: true) { _, _ in
                if let jump = store.jump, ids.contains(jump.host) {
                    store.jump = nil
                    if store.snapshot.connection != jump.host { store.watch(jump.host) }
                    store.section = jump.section
                } else if ids.isEmpty {
                    if !store.snapshot.connection.isEmpty { store.unwatch() }
                } else if !ids.contains(store.snapshot.connection) {
                    let focused = MonitorDisplay.connection(of: sessions.focusedSession?.target)
                    let connected = targets.first(where: \.connected)?.id
                    if let id = [lastHost, focused, connected].compactMap({ $0 }).first(where: ids.contains) {
                        store.watch(id)
                    } else if !store.snapshot.connection.isEmpty {
                        store.unwatch()
                    }
                }
            }
            .onChange(of: store.snapshot.connection) { _, id in if !id.isEmpty { lastHost = id } }
            .onChange(of: window.visible) { _, visible in if !visible { store.follow(false) } }
            .onDisappear { store.unwatch() }
            .modifier(SiteSheets())
            .sheet(item: Binding(get: { store.plugins.dialog }, set: { next in
                if next == nil, let pluginDialog { store.closePluginDialog(pluginDialog) }
            })) { dialog in
                PluginSheet(ticket: dialog.id).id(dialog.id)
            }
            .sheet(item: $store.packagePrompt) { PackageDialog(prompt: $0) }
            .sheet(item: $store.securitySheet) { SecurityDialog(sheet: $0) }
            .sheet(item: $store.ruleEditor) { FirewallEditor(draft: $0) }
            .sheet(item: $store.firewallConfirmation) { FirewallConfirm(request: $0) }
            .sheet(isPresented: Binding(get: { store.forceCert != nil }, set: { if !$0 { store.forceCert = nil } })) {
                if let cert = store.forceCert { ForceRenewal(cert: cert) }
            }
            .sheet(item: $store.pending) { ServiceConfirmation(request: $0) }
            .sheet(item: $store.editor) { CronEditorSheet(editor: $0) }
            .sheet(item: $store.backups) { CronBackups(history: $0) }
    }
}

private enum Rail {
    static let cell = CGSize(width: 36, height: 32)
    static let line: CGFloat = 28
    static let edge: CGFloat = 8
    static let gap: CGFloat = 4
    static let status: CGFloat = 5
    static let alert: CGFloat = 6
}

struct ManageSidebar: View {
    var compact = false
    @FocusState private var focused: ManageStore.Section?
    @State private var hovered: ManageStore.Section?
    @ControlMotion private var motion
    @Environment(ManageStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let state = store.snapshot
        let selected = !state.connection.isEmpty
        let name = selected ? state.name : L("ui-manage-choose")
        let choices = hosts.commandTargets().map { host in
            Choice(value: host.id, title: host.name, identifier: "manage-host-\(host.id)",
                   dot: host.connected ? .filled(.statusOk) : .hollow(.textTertiary))
        }
        let box = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        let picker = MenuButton(labelID: "ui-panel-hosts", value: name, identifier: "manage-host", choices: choices,
                                selected: state.connection, canOpen: { !choices.isEmpty }, pick: store.watch) { _ in
            let user = hosts.hosts.row(id: state.connection)?.user ?? ""
            let dot = StatusDot(state: state.status == .disconnected ? .offline : .ok)
            if compact {
                Group {
                    if selected { Text(name.prefix(1).uppercased()).font(Font(theme.font(.small, weight: .semibold))) }
                    else { Image(icon: .hardDrives).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true) }
                }
                .frame(width: Rail.cell.width, height: Rail.cell.height)
                .background(theme.color(.panelRaised), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                .overlay(alignment: .bottomTrailing) {
                    if selected { dot.scaleEffect(1.5).padding(Rail.status) }
                }
                .rokanTooltip(user.isEmpty ? name : "\(name) · \(user)")
            } else {
                HStack(spacing: theme.spacing(0)) {
                    if selected { dot }
                    Text(name).lineLimit(1).truncationMode(.middle).rokanTooltip(name, when: .truncated)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if !user.isEmpty {
                        Text(user).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            .lineLimit(1).truncationMode(.middle).rokanTooltip(user, when: .truncated)
                    }
                    Image(icon: .caretDown).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                .padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h32))
                .background(theme.color(.field), in: box)
                .overlay(box.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
            }
        }
        .disabled(choices.isEmpty)
        VStack(spacing: 0) {
            if compact {
                picker.padding(.top, Rail.edge)
                theme.color(.separator).frame(width: Rail.line, height: 1).padding(.vertical, Rail.gap)
            } else {
                SidebarTop { picker }.padding(.bottom, theme.spacing(3))
            }
            VStack(spacing: compact ? 2 : 0) {
                ForEach(store.sections, id: \.self) { section in
                    sectionButton(section, active: selected && store.section == section)
                }
            }
            .slidingSelection(store.section)
            .disabled(!selected)
            .opacity(selected ? 1 : Double(theme.metrics.disabledOpacity))
            .padding([.horizontal, .bottom], compact ? 0 : theme.spacing(1))
            Spacer(minLength: 0)
            if compact { dockControls.padding(.bottom, Rail.edge) }
        }
    }

    private func sectionButton(_ section: ManageStore.Section, active: Bool) -> some View {
        let theme = settings.theme
        let count = store.count(for: section)
        let button = Button { store.section = section } label: {
            if compact {
                let tint: ThemeColorName = active ? .textEmphasis : .textSecondary
                Image(icon: section.symbol).glyph(16)
                    .foregroundStyle(theme.color(tint))
                    .hoverAct(section == .plugins ? nil : section.symbol, size: 16, color: tint, hovering: hovered == section, motion: motion)
                    .frame(width: Rail.cell.width, height: Rail.cell.height)
                    .overlay(alignment: .topTrailing) {
                        if store.alertCount(for: section) && count != nil {
                            Circle().fill(theme.color(.statusWarn)).frame(width: Rail.alert, height: Rail.alert).padding(Rail.alert)
                        }
                    }
                    .contentShape(Rectangle())
            } else {
                ListRow(symbol: section.symbol, animateIcon: section != .plugins, text: section.title, meta: count, compactMeta: true, alertMeta: store.alertCount(for: section))
            }
        }
        .buttonStyle(.plain)
        .animation(motion.hover, value: active)
        .background {
            if active {
                RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                    .fill(theme.color(.selectionNav))
                    .raised(.selected, radius: CGFloat(theme.metrics.radius))
                    .selectionShape()
            }
        }
        .accessibilityAddTraits(active ? .isSelected : [])
        .accessibilityIdentifier("manage-\(section)")
        return Group {
            if compact {
                let label = count.map { "\(section.title) · \($0)" } ?? section.title
                button
                    .onHover { inside in
                        if inside { hovered = section }
                        else if hovered == section { hovered = nil }
                    }
                    .focusable()
                    .focused($focused, equals: section)
                    .onKeyPress(keys: [.upArrow, .downArrow, .return]) { key in
                        if key.key == .return {
                            store.section = section
                        } else if let index = store.sections.firstIndex(of: section) {
                            let next = index + (key.key == .upArrow ? -1 : 1)
                            if store.sections.indices.contains(next) { focused = store.sections[next] }
                        }
                        return .handled
                    }
                    .accessibilityLabel(label)
                    .rokanTooltip(label)
            } else {
                button
            }
        }
    }
}

struct ManagePage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    private struct Load: Equatable {
        let connection: String
        let connectionVersion: UInt64
        let status: ManageStatus
        let system: ManageSystem
        let section: ManageStore.Section
        let files: Bool
        let visible: Bool
    }

    var body: some View {
        let load = Load(connection: store.snapshot.connection, connectionVersion: store.snapshot.connectionVersion,
                        status: store.snapshot.status, system: store.snapshot.system,
                        section: store.section, files: store.filesMode, visible: window.visible)
        VStack(spacing: 0) {
            if store.snapshot.status == .available {
                Group {
                    switch store.section {
                    case .services: ServiceTable()
                    case .cron: CronTableView()
                    case .logs: ManageLogs()
                    case .firewall: FirewallPage()
                    case .security: SecurityPage()
                    case .sites: SitesPage()
                    case .certs: CertsPage()
                    case .plugins: PluginsPage()
                    }
                }
                .modifier(ContentEntrance(id: store.section))
            } else {
                ManageState()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(settings.theme.color(.background))
        .task(id: load) {
            guard load.visible, load.status == .available else { return }
            await store.refresh()
            while !Task.isCancelled && load.section == .services {
                do { try await Task.sleep(for: .seconds(5)) } catch { return }
                await store.refresh(periodic: true)
            }
        }
    }
}

struct ManageInspector: View {
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        let service = store.section == .services
        let job = store.section == .cron ? store.job : nil
        let site = store.section == .sites ? store.selectedSite : nil
        let cert = store.section == .certs ? store.selectedCert : nil
        let forward = store.section == .firewall ? app.tunnels.forwards(store.snapshot.connection).detail : nil
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(settings.theme.metrics.h44)) {
                if service, let row = store.selected {
                    StatusDot(state: DotState(serviceDot(service: row)))
                    Text(row.unit).font(Font(settings.theme.font(.title)))
                    Spacer(minLength: 0)
                    if row.active != "active" {
                        Button { store.request(row, .start) } label: { Label(L("manage-start"), icon: .play) }
                            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                            .fixedSize().disabled(store.refused(row, .start))
                    } else {
                        IconButton(symbol: .stopFill, label: L("ui-manage-stop-service") + " " + row.unit + "…", size: .inline,
                                   action: { store.request(row, .stop) }, identifier: "manage-service-stop")
                            .disabled(store.refused(row, .stop))
                    }
                    ServiceMenu(row: row)
                } else if let site {
                    Image(icon: .globe).glyph(CGFloat(settings.theme.metrics.icon)).accessibilityHidden(true)
                    Text(siteDomain(site: site)).font(Font(settings.theme.font(.title))).truncationMode(.middle).lineLimit(1)
                    Spacer(minLength: 0)
                    if let detail = store.siteDetail { SiteMenu(detail: detail) }
                } else if let cert {
                    Image(icon: .sealCheck).glyph(CGFloat(settings.theme.metrics.icon)).accessibilityHidden(true)
                    let name = certPrimaryName(cert: cert)
                    Text(name).font(Font(settings.theme.font(.mono, weight: .bold))).truncationMode(.middle).rokanTooltip(name, when: .truncated)
                    Spacer(minLength: 0)
                } else if let job {
                    Image(icon: .clock).glyph(CGFloat(settings.theme.metrics.icon)).accessibilityHidden(true)
                    Text(jobTitle(job: job)).font(Font(settings.theme.font(.title)))
                    Spacer(minLength: 0)
                    if case .cron(let source, let entry) = job {
                        IconButton(symbol: .pencilSimple, label: L("ui-menu-edit") + "…", size: .inline) {
                            store.edit(source, entry: entry)
                        }.disabled(store.refused(job))
                    }
                    JobMenu(job: job)
                } else if let forward {
                    ForwardTitle(dot: forward.dot, title: forward.title)
                    Spacer(minLength: 0)
                } else {
                    Text(store.section.title)
                    Spacer()
                }
                dockControls
            }.dockMoves()
            if store.inspectorError { ManageErrorBar() }
            if let cert {
                CertInspector(cert: cert)
            } else {
                ScrollView {
                    VStack(spacing: 0) {
                        if service, let row = store.selected {
                            ServiceInspector(row: row)
                        } else if let site {
                            SiteInspector(site: site)
                        } else if let job {
                            CronInspector(job: job).id(store.snapshot.connection)
                        } else if let forward {
                            ForwardInspector(connection: store.snapshot.connection, detail: forward)
                        }
                    }
                    .overlayScrollers(fade: .panel)
                }
                .background(settings.theme.color(.panel))
            }
        }
        .onAppear { store.inspectorVisible = true }
        .onDisappear { store.inspectorVisible = false }
    }
}

struct ManageToolbar<Filters: View, Actions: View>: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @ViewBuilder let filters: () -> Filters
    @ViewBuilder let actions: () -> Actions

    var body: some View {
        let theme = settings.theme
        let mac = store.snapshot.system == .mac
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            if store.section == .sites {
                NavTabs(panel: true, choices: [
                    Choice(value: false, title: L("ui-site-tab-sites"), identifier: "site-list-tab"),
                    Choice(value: true, title: L("ui-site-tab-stats"), identifier: "site-stats-tab")
                ], selected: store.stats.visible) { visible in
                    if visible { Task { await store.showStats(for: store.stats.row, range: store.stats.range) } }
                    else { store.hideStats() }
                }.fixedSize()
            } else {
                Text(mac && store.section == .logs ? L("ui-manage-log-files") : store.section.title)
                    .font(Font(theme.font(.title))).accessibilityAddTraits(.isHeader)
            }
            filters()
            Spacer(minLength: 0)
            actions()
            IconButton(symbol: .arrowClockwise, label: L("ui-hosts-refresh"), animateIcon: true) {
                if store.section == .plugins { store.refreshPlugins() }
                else { Task { await store.refresh() } }
            }
        }
        if mac {
            PanelHeader {
                Text(L("manage-mac-unsupported")).padding(.leading, theme.spacing(0))
                Spacer()
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        }
        if store.section == .services || store.section == .cron {
            PanelHeader {
                Text(store.snapshot.name + (store.snapshot.agentVersion.map { " · agent " + $0 } ?? ""))
                Spacer()
                if store.section == .services { Text(L("ui-manage-refresh")) }
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        }
        if store.truncated {
            PanelHeader {
                Text(L("ui-manage-truncated"))
                Spacer()
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textAlert))
        }
        if !store.inspectorError { ManageErrorBar() }
    }
}

struct ManageSearch: View {
    let key: String
    @Binding var text: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        TextInput(key, text: $text, identifier: key, placeholder: L(key), icon: .magnifyingGlass, showsLabel: false)
            .frame(maxWidth: CGFloat(settings.theme.metrics.dockMin))
    }
}

struct ManageCommand: View {
    let text: String
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var pasteboard

    var body: some View {
        let theme = settings.theme
        HStack(alignment: .top, spacing: theme.spacing(1)) {
            Text(verbatim: text).font(Font(theme.font(.small)).monospaced()).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            IconButton(symbol: .copy, label: L("ui-copy-command"), size: .inline,
                       action: { pasteboard.copy(text) }, identifier: "manage-copy-command")
        }
        .padding(.leading, theme.spacing(2))
        .padding(.trailing, theme.spacing(0))
        .padding(.vertical, theme.spacing(1))
        .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
    }
}

struct ManageErrorBar: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if let issue = store.issue {
            let theme = settings.theme
            HStack {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    if store.inspectorError {
                        ErrorText(text: L("ui-manage-failed-action", ["action": issue.action]))
                        Text(verbatim: issue.message).font(Font(theme.font(.mono)))
                    } else {
                        ErrorText(text: issue.message)
                    }
                }.textSelection(.enabled)
                Spacer(minLength: 0)
                IconButton(symbol: .x, label: L("ui-close"), size: .inline) { store.issue = nil }
            }.padding(theme.spacing(2)).foregroundStyle(theme.color(.textSecondary))
            if let detail = issue.detail { DiagnosticOutput(text: detail) }
        }
    }
}

struct DiagnosticOutput: View {
    let text: String

    var body: some View {
        if !text.isEmpty {
            DisclosureGroup(L("ui-sec-output")) { PanelOutput(text: text) }
        }
    }
}

private struct ManageState: View {
    @Environment(HostsStore.self) private var hosts
    @Environment(WindowState.self) private var window
    @Environment(EditorStore.self) private var editor

    @Environment(ManageStore.self) private var store
    @Environment(AppModel.self) private var app
    @Environment(MonitorStore.self) private var monitor
    @Environment(SessionsStore.self) private var sessions
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let state = store.snapshot
        let theme = settings.theme
        VStack(spacing: theme.spacing(3)) {
            if state.connection.isEmpty {
                let hasHosts = !hosts.commandTargets().isEmpty
                heading(.terminalWindow, L(hasHosts ? "ui-manage-select-host" : "ui-manage-no-hosts"))
                Text(L(hasHosts ? "ui-manage-select-note" : "ui-manage-no-hosts-note"))
                if !hasHosts {
                    Button {
                        Task { await window.newConnection(app: app, editor: editor) }
                    } label: { Label(L("ui-manage-add"), icon: .plus) }
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .accessibilityIdentifier("manage-add-host")
                }
            } else if state.status == .checking {
                Spinner()
                Text(L("ui-manage-checking"))
            } else if let empty = state.empty {
                heading(empty.locked ? .lock : state.status == .disconnected ? .terminalWindow : .cpu, empty.title)
                if !empty.detail.isEmpty { Text(verbatim: empty.detail) }
                if let error = state.agentError {
                    ErrorText(text: error)
                }
                switch state.status {
                case .disconnected:
                    Button(empty.action) { sessions.connect(connection: state.connection) }
                case .probeFailed:
                    Button(empty.action) { monitor.retry("agent", for: state.connection) }
                case .notInstalled, .needsUpdate:
                    Button(empty.action) {
                        Task {
                            do { try await monitor.installAgent(connection: state.connection) }
                            catch { if store.snapshot == state { store.issue = .init(error) } }
                        }
                    }
                case .unsupported:
                    Button {
                        if let session = sessions.snapshot.sessions.first(where: {
                            MonitorDisplay.connection(of: $0.target) == state.connection && $0.status == .connected
                        }) {
                            sessions.focus(session: session.id)
                        } else {
                            sessions.connect(connection: state.connection)
                        }
                        app.navigate(to: .terminal)
                    } label: {
                        Label(empty.action, icon: .terminalWindow)
                    }
                case .checking, .available: EmptyView()
                }
            }
            ManageErrorBar()
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .foregroundStyle(theme.color(.textSecondary)).multilineTextAlignment(.center)
        .padding(theme.spacing(6)).frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    @ViewBuilder private func heading(_ symbol: Icon, _ title: String) -> some View {
        Image(icon: symbol).glyph(CGFloat(settings.theme.metrics.icon)).foregroundStyle(settings.theme.color(.icon)).accessibilityHidden(true)
        Text(title).font(Font(settings.theme.font(.title))).foregroundStyle(settings.theme.color(.textEmphasis))
    }
}
