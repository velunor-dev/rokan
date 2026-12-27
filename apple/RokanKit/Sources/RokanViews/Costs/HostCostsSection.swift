// The costs of a host in its inspector, connected or not. A single record is edited from the heading; several carry their
// names and each its own button. Until the costs were read there is no section.
import RokanCore
import RokanKit
import SwiftUI

struct HostCostsSection: View {
    let connection: String
    let expanded: Binding<Bool>
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if let shown = costs.host(connection) { section(shown) }
    }

    private func section(_ shown: HostCosts) -> some View {
        let several = shown.entries.count > 1
        return PanelShell(
            title: L("ui-nav-costs"), meta: shown.meta, monitor: true, expanded: shown.entries.isEmpty ? nil : expanded,
            expansionRows: shown.entries.reduce(0) { $0 + $1.facts.count + (several ? 1 : 0) }
        ) {
            if shown.entries.isEmpty {
                Button(L("ui-fw-add")) { costs.update { $0.openForm(start: .host(connection: connection)) } }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    .accessibilityLabel(L("ui-costs-add-cost"))
                    .accessibilityIdentifier("host-detail-cost-add")
            } else if !several {
                edit(shown.entries[0])
            }
        } content: {
            ForEach(shown.entries, id: \.id) { entry in
                if several {
                    HStack(spacing: 0) {
                        Text(entry.name).font(Font(settings.theme.font(.body, weight: .medium))).foregroundStyle(settings.theme.color(.text))
                            .lineLimit(1).truncationMode(.middle).rokanTooltip(entry.name, when: .truncated)
                        Spacer(minLength: settings.theme.spacing(1))
                        edit(entry)
                    }
                    .padding(.leading, settings.theme.spacing(2)).padding(.trailing, settings.theme.spacing(0))
                    .frame(height: CGFloat(settings.theme.metrics.h28))
                }
                CostFacts(facts: entry.facts, identifier: "host-detail-cost-\(entry.id)")
            }
        }
    }

    private func edit(_ entry: HostCost) -> some View {
        IconButton(symbol: .pencilSimple, label: L("ui-costs-edit"), size: .inline,
                   action: { costs.update { $0.openForm(start: .edit(id: entry.id)) } }, identifier: "host-detail-cost-edit-\(entry.id)")
    }
}
