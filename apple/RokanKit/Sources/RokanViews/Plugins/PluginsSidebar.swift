// The filters of the plugins page. Collapsed, the sidebar is a rail; its search button opens the sidebar with the field
// focused.
import RokanCore
import RokanKit
import SwiftUI

struct PluginsSidebar: View {
    var compact = false
    @Environment(PluginsStore.self) private var plugins
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        if compact { rail } else { sidebar }
    }

    private var rail: some View {
        VStack(spacing: 0) {
            let search = RailItem(identifier: "plugins-search", title: L("ui-plugins-search"), icon: .magnifyingGlass) {
                window.searchesPlugins = true
                Task { await window.toggleDock(.leading, page: .plugins, settings: settings) }
            }
            RailGroups(groups: [[search], [PluginFilter.all, .installed, .updates, .hosts, .local].map { filter in
                RailItem(identifier: filter.identifier, title: pluginFilterTitle(filter: filter), icon: filter.icon, detail: "\(count(filter))",
                         selected: plugins.snapshot.filter == filter) { pick(filter) }
            }])
            .padding(.top, Rail.edge)
            Spacer(minLength: 0)
            dockControls.padding(.bottom, Rail.edge)
        }
    }

    private var sidebar: some View {
        let theme = settings.theme
        return VStack(spacing: theme.spacing(3)) {
            SidebarTop {
                CommandField(text: plugins.snapshot.query, placeholder: L("ui-plugins-search"), identifier: "plugins-search",
                             focusOnAppear: window.searchesPlugins, icon: .magnifyingGlass) { text in
                    plugins.update { $0.setQuery(query: text) }
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach([PluginFilter.all, .installed, .updates], id: \.self, content: item)
                    SectionTitle(titleID: "ui-plugins-place")
                    ForEach([PluginFilter.hosts, .local], id: \.self, content: item)
                }
                .overlayScrollers(fade: .background)
            }
            .scrollIndicators(.automatic)
            .background(SidebarKeyLoop())
            .padding([.horizontal, .bottom], theme.spacing(1))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .onAppear { window.searchesPlugins = false }
    }

    private func item(_ filter: PluginFilter) -> some View {
        SidebarItem(title: pluginFilterTitle(filter: filter), identifier: filter.identifier, selected: plugins.snapshot.filter == filter,
                    count: SidebarModel.count(count(filter))) {
            Image(icon: filter.icon).resizable().scaledToFit().foregroundStyle(settings.theme.color(.textSecondary)).accessibilityHidden(true)
        } action: { pick(filter) }
    }

    private func pick(_ filter: PluginFilter) {
        plugins.update { $0.setFilter(filter: filter) }
    }

    private func count(_ filter: PluginFilter) -> UInt32 {
        let counts = plugins.snapshot.counts
        return switch filter {
        case .all: counts.all
        case .installed: counts.installed
        case .updates: counts.updates
        case .hosts: counts.hosts
        case .local: counts.local
        }
    }
}

private extension PluginFilter {
    var identifier: String { "plugins-filter-\(self)" }

    var icon: Icon {
        switch self {
        case .all: .listBullets
        case .installed: .puzzle
        case .updates: .arrowClockwise
        case .hosts: .hardDrives
        case .local: .terminalWindow
        }
    }
}
