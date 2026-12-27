// The scopes of the costs page. The core groups, names and counts them.
import RokanCore
import RokanKit
import SwiftUI

struct CostsSidebar: View {
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let snapshot = costs.snapshot
        VStack(spacing: theme.spacing(3)) {
            SidebarTop {
                CommandField(text: snapshot.filter, placeholder: L("ui-costs-filter"), identifier: "costs-filter", icon: .magnifyingGlass) { text in
                    costs.update { $0.setFilter(text: text) }
                }
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(snapshot.scopes, id: \.scope) { row in
                        if let heading = row.heading { SectionTitle(title: heading) }
                        item(row, selected: row.scope == snapshot.scope)
                    }
                }
                .overlayScrollers(fade: .background)
            }
            .scrollIndicators(.automatic)
            .background(SidebarKeyLoop())
            .padding([.horizontal, .bottom], theme.spacing(1))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    @ViewBuilder private func item(_ row: CostScopeRow, selected: Bool) -> some View {
        let count = SidebarModel.count(row.count)
        let pick = { costs.update { $0.show(scope: row.scope) } }
        if let icon = row.scope.icon {
            SidebarItem(title: row.title, identifier: row.scope.identifier, selected: selected, count: count) {
                Image(icon: icon).resizable().scaledToFit().foregroundStyle(settings.theme.color(.textSecondary)).accessibilityHidden(true)
            } action: { pick() }
        } else {
            SidebarItem(title: row.title, identifier: row.scope.identifier, selected: selected, count: count) { EmptyView() } action: { pick() }
        }
    }
}

extension CostScope {
    var icon: Icon? {
        switch self {
        case .all: .listBullets
        case .hosts: .hardDrives
        case .domains: .globe
        case .vendor, .unrecorded, .undated: nil
        }
    }

    var identifier: String {
        switch self {
        case .all: "costs-scope-all"
        case .hosts: "costs-scope-hosts"
        case .domains: "costs-scope-domains"
        case .vendor(let name): "costs-vendor-\(name)"
        case .unrecorded: "costs-scope-unrecorded"
        case .undated: "costs-scope-undated"
        }
    }
}
