// Main window shell and sheet presentation shared with welcome. Preserve DockArea identity across docked pages
// so sidebar state survives navigation. Present page forward edits outside the centre since maximizing a dock
// can unmount it. Clear inspector selection on leaving overview, never just because its table disappeared.
// Each sheet needs its own dropdown host above the window overlay.
// A window loses key status once its sheet attaches, so the scrim's fade out usually finds the window unfocused and the
// scrim leaves at once.
import RokanCore
import RokanKit
import SwiftUI

public struct Shell: View {
    private let model: AppModel
    private let registry: ShortcutRegistry
    private let sessions: SessionsStore
    private let samples: [Panel]
    @State private var displayedPage: AppPage?
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(ActivityStore.self) private var activity
    @Environment(HostsStore.self) private var hosts
    @Environment(ForwardsStore.self) private var forwards
    @Environment(TransfersStore.self) private var transfers
    @Environment(CommandsStore.self) private var commands
    @Environment(ContainersStore.self) private var containers
    @Environment(FilesStore.self) private var files
    @Environment(CostsStore.self) private var costs
    @Environment(PluginsStore.self) private var plugins

    public init(model: AppModel, registry: ShortcutRegistry, sessions: SessionsStore, samples: [Panel] = []) {
        self.model = model
        self.registry = registry
        self.sessions = sessions
        self.samples = samples
    }

    private var dock: DockModel? {
        guard let key = WindowState.layoutPage(model.page) else { return nil }
        var panels = Panels.list(
            page: model.page, activity: activity, hosts: hosts, forwards: forwards, transfers: transfers, commands: commands, files: files,
            samples: samples, containers: containers, manage: model.manage, ai: model.ai, tunnels: model.tunnels, costs: costs, plugins: plugins
        )
        if model.page == .overview {
            if window.batch.active {
                panels.removeAll { $0.id == "host-detail" }
                panels.append(Panel(id: "host-detail", title: L("ui-batch"), icon: .listChecks, dock: .trailing, header: true) {
                    AnyView(BatchSelection())
                })
            }
            if !model.batchRuns.isEmpty {
                panels.append(Panel(id: "batch-results", title: L("ui-batch-results"), icon: .terminalWindow, dock: .bottom, header: true) {
                    AnyView(BatchResults())
                })
            }
        }
        return DockModel(page: key, panels: panels, settings: settings, window: window)
    }

    public var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let dock = self.dock
        let changing = displayedPage != nil && displayedPage != model.page
        VStack(spacing: 0) {
            TopBar(model: model, registry: registry, sessions: sessions, dock: dock)
                .transaction(value: model.page) { transaction in
                    if !model.pageWasSelected { transaction.disablesAnimations = true }
                }
            Group {
                if let dock {
                    let batch = model.page == .overview && window.batch.active
                    let centerMin = CGSize(
                        width: max(window.centerMin[dock.page] ?? 0, CGFloat(metrics.centerMinWidth)),
                        height: CGFloat(metrics.centerMinHeight + (batch ? metrics.h40 : 0))
                    )
                    DockArea(model: dock, centerMin: centerMin, footer: batch ? AnyView(BatchBar()) : nil) {
                        Group {
                            switch model.page {
                            case .overview: OverviewPage()
                            case .transfers: TransfersPage()
                            case .containers: ContainersPage()
                            case .manage: ManagePage()
                            case .ai: AiPage()
                            case .costs: CostsPage()
                            case .plugins: PluginsPage()
                            case .forwards: ForwardsPage()
                            default: TerminalPage(store: sessions, registry: registry)
                            }
                        }
                        .environment(\.enteringPage, false)
                    }
                    .forwardSheet(origin: .page)
                } else {
                    SettingsPage(registry: registry)
                }
            }
            .environment(\.enteringPage, changing && model.pageWasSelected)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            StatusBar(version: Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "")
        }
        .modifier(ContainerPresentation())
        .modifier(ManagePresentation())
        .environment(model.manage)
        .modifier(AiPresentation())
        .dropdownHost()
        .onChange(of: model.page, initial: true) { old, page in
            displayedPage = page
            guard old != page else { return }
            (window.notifications, window.transfersList) = (false, false)
            if page != .overview { hosts.selected = nil }
        }
        .sheet(item: Bindable(window.batch).request) { request in
            BatchConfirmation(request: request)
        }
        .windowSheets(window)
        .modifier(LatencyPresentation())
        .modifier(TunnelPresentation())
        .modifier(CostsPresentation())
        .modifier(PluginsPresentation())
        .modifier(DesktopFailures())
    }
}

extension View {
    func windowSheets(_ window: WindowState) -> some View {
        @Bindable var window = window
        return onGeometryChange(for: CGSize.self) { $0.size } action: { window.size = $0 }
            .overlay { Scrim(shown: window.sheet != nil || window.files.form != nil || window.bench != nil || window.route != nil) }
            .sheet(item: $window.bench) { request in
                BenchFlow(request: request)
            }
            .sheet(item: $window.route) { RouteSheet(entry: $0) }
            .sheet(item: $window.sheet) { sheet in
                switch sheet {
                case .editor: EditorSheet(maxHeight: window.size.height * 0.85, maxWidth: window.size.width)
                case .syncInput: SyncInputSheet()
                case .windowsSetup: WindowsSetupSheet()
                case .importer: ImportSheet(maxHeight: window.size.height * 0.85, maxWidth: window.size.width)
                }
            }
    }
}
