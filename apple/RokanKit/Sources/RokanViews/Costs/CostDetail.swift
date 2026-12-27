// The selected record. The core words its facts and decides what it offers; hosts are linked in its form. Another record
// starts at the top, the same one keeps its place when it is renewed.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct CostDetailPanel: View {
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        if let detail = costs.snapshot.detail {
            let theme = settings.theme
            let actions = CostActions(costs: costs, status: window.costsStatus, confirmer: confirmer)
            VStack(spacing: 0) {
                header(detail, actions)
                if window.maximized.contains("costs"), let error = window.costsStatus.error {
                    ErrorText(text: error).padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(1))
                        .accessibilityIdentifier("costs-error")
                }
                ScrollView {
                    VStack(spacing: 0) {
                        buttons(detail, actions)
                        if let banner = detail.banner {
                            PanelBanner(title: banner.title, detail: banner.text, symbol: .warning, alert: banner.tone == .alert, warning: banner.tone == .warning)
                                .accessibilityElement(children: .combine)
                                .accessibilityIdentifier("cost-banner")
                        }
                        sections(detail, actions)
                    }
                    .overlayScrollers(fade: .panel)
                }
                .id(detail.id)
                .background(theme.color(.panel))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("cost-detail")
        }
    }

    private func header(_ detail: CostDetail, _ actions: CostActions) -> some View {
        let theme = settings.theme
        return PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Image(icon: detail.kind.icon).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.icon)).accessibilityHidden(true)
            Text(detail.name)
                .font(Font(theme.font(.title)))
                .foregroundStyle(theme.color(.textEmphasis))
                .truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .rokanTooltip(detail.name, when: .truncated)
                .accessibilityIdentifier("cost-detail-name")
            RokanMenu(title: L("ui-costs-more")) {
                MenuEntry.entries(actions.menu(detail.id, actions: detail.actions))
            } label: {
                Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h32))
            }
            .fixedSize()
            .accessibilityLabel(L("ui-costs-more"))
            .accessibilityIdentifier("cost-detail-more")
            dockControls
        }
    }

    private func buttons(_ detail: CostDetail, _ actions: CostActions) -> some View {
        let theme = settings.theme
        return Flow(spacing: theme.spacing(1)) {
            ForEach(detail.actions, id: \.self) { action in
                Button { actions.perform(action, detail.id) } label: {
                    Label(L(action == .renew ? "ui-costs-renewed" : "ui-costs-look-up"), icon: action.icon)
                }
                .accessibilityIdentifier("cost-detail-\(action.name)")
            }
            Button { actions.edit(detail.id) } label: { Label(L("ui-host-action-edit"), icon: .pencilSimple) }
                .accessibilityIdentifier("cost-detail-edit")
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(theme.spacing(2))
    }

    @ViewBuilder private func sections(_ detail: CostDetail, _ actions: CostActions) -> some View {
        DetailGroup(title: L("costs-column-renewal")) { CostFacts(facts: detail.renewal, identifier: "cost-renewal") }
        if !detail.registry.isEmpty {
            DetailGroup(title: L("ui-costs-registry")) { CostFacts(facts: detail.registry, identifier: "cost-registry") }
        }
        if detail.kind == .host {
            DetailGroup(title: L("ui-key-related"), meta: "\(detail.hosts.count)") {
                IconButton(symbol: .plus, label: L("ui-key-related"), size: .inline, action: { actions.edit(detail.id) }, identifier: "cost-hosts-edit")
            } content: {
                if detail.hosts.isEmpty { note(L("ui-costs-no-hosts"), quiet: true) }
                ForEach(detail.hosts, id: \.connection) { host in
                    ListRow(state: host.connected ? .ok : .offline, text: host.name, meta: host.address)
                        .accessibilityValue(L(host.connected ? "ui-host-status-connected" : "ui-host-status-idle"))
                        .accessibilityIdentifier("cost-host-\(host.connection)")
                }
            }
        }
        DetailGroup(title: L("ui-editor-notes")) {
            note(detail.notes.isEmpty ? L("ui-costs-no-notes") : detail.notes, quiet: detail.notes.isEmpty)
                .accessibilityIdentifier("cost-notes")
        }
    }

    private func note(_ text: String, quiet: Bool) -> some View {
        let theme = settings.theme
        return Text(text)
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(quiet ? .textTertiary : .textSecondary))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(0))
    }
}

struct CostFacts: View {
    let facts: [CostFact]
    let identifier: String

    var body: some View {
        VStack(spacing: 0) {
            ForEach(facts.indexed, id: \.offset) { index, fact in
                KeyValueLine(title: fact.title, value: fact.value, color: fact.tone.color, identifier: "\(identifier)-\(index)",
                             tail: fact.tail.map { ($0.text, $0.tone.color) })
            }
        }
        .minimumScaleFactor(0.8)
    }
}
