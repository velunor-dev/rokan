// The costs of hosts and domains. The shell presents the form outside the centre, so a maximized dock cannot hide it.
// Reserve the larger of the retained columns and the toolbar before docks collapse.
import RokanCore
import RokanKit
import SwiftUI

public struct CostsPage: View {
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @State private var width: CGFloat = 0
    @State private var toolbarWidth: CGFloat = 0
    @State private var widths = CostWidths()

    public init() {}

    public var body: some View {
        let theme = settings.theme
        let snapshot = costs.snapshot
        let actions = CostActions(costs: costs, status: window.costsStatus, confirmer: confirmer)
        let record = ColumnRecord(table: "costs", defs: snapshot.columns, settings: settings, status: window.costsStatus)
        let columns = widths.widened(record.columns(), costs: snapshot, theme: theme)
        let scale = CGFloat(theme.metrics.scale)
        let retained = Set(TableLayout.shown(columns, available: 0, scale: scale))
        let need = max(columns.filter { retained.contains($0.id) }.reduce(0) { $0 + $1.points(scale) }, toolbarWidth)
        VStack(alignment: .leading, spacing: 0) {
            CostsToolbar { toolbarWidth = $0 }
            Group {
                if let empty = snapshot.empty {
                    self.empty(empty)
                } else if snapshot.loaded {
                    if snapshot.scope == .unrecorded {
                        UnrecordedHosts()
                    } else {
                        VStack(spacing: 0) {
                            CostSummary()
                            CostTable(costs: costs, record: record, columns: columns, theme: theme, width: width, window: window, actions: actions)
                                .choosesColumns { ColumnChooser(identifier: "costs-columns-panel", record: record, close: $0) }
                                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                        }
                    }
                } else if let error = snapshot.error {
                    CostsMessage(icon: .warning, title: L("ui-costs-failed"), text: error, identifier: "costs-failed") {
                        ActionButton("ui-retry", icon: .arrowClockwise, identifier: "costs-retry", busy: false, error: nil) {
                            Task { await costs.reload() }
                        }
                    }
                } else {
                    Color.clear
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            if let error = window.costsStatus.error ?? (snapshot.loaded ? snapshot.error : nil) {
                ErrorText(text: error)
                    .lineLimit(1)
                    .rokanTooltip(error, when: .truncated)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
                    .accessibilityIdentifier("costs-error")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: need, initial: true) { window.centerMin["costs"] = need }
        .task { await costs.reload() }
    }

    @ViewBuilder private func empty(_ empty: CostEmpty) -> some View {
        switch empty {
        case .first(let title, let text):
            CostsMessage(icon: .currencyCircleDollar, title: title, text: text, identifier: "costs-empty") {
                Button { costs.update { $0.openForm(start: .host(connection: nil)) } } label: { Label(L("ui-costs-first-host"), icon: .hardDrives) }
                    .accessibilityIdentifier("costs-empty-host")
                Button { costs.update { $0.openForm(start: .domains) } } label: { Label(L("ui-costs-first-domain"), icon: .globe) }
                    .accessibilityIdentifier("costs-empty-domains")
            }
        case .noMatch(let title):
            NoMatches(title: title, page: "costs") { costs.update { $0.clearFilter() } }
        case .recorded(let title):
            CostsMessage(icon: .checkCircle, title: title, identifier: "costs-recorded") { EmptyView() }
        }
    }
}

private struct CostsMessage<Buttons: View>: View {
    let icon: Icon
    let title: String
    var text: String?
    let identifier: String
    @ViewBuilder let buttons: () -> Buttons
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(1)) {
            Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.textTertiary)).accessibilityHidden(true)
            Text(title).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis))
            if let text {
                Text(text).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 8 * theme.spacing(6))
            }
            HStack(spacing: theme.spacing(1), content: buttons)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .padding(.top, theme.spacing(1))
        }
        .multilineTextAlignment(.center)
        .padding(.horizontal, theme.spacing(6))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}

private struct UnrecordedHosts: View {
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            row(header: true, name: Text(L("ui-key-name")), group: L("ui-editor-group")) { EmptyView() }
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(costs.snapshot.unrecorded, id: \.connection) { host in
                        row(name: Text(host.name), tip: host.name, group: host.group) {
                            Button(L("ui-costs-add-cost")) { costs.update { $0.openForm(start: .host(connection: host.connection)) } }
                                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                                .accessibilityIdentifier("cost-add-\(host.connection)")
                        }
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("cost-host-\(host.connection)")
                    }
                }
                .overlayScrollers(fade: .background)
            }
        }
        .foregroundStyle(theme.color(.text))
    }

    private func row(header: Bool = false, name: Text, tip: String = "", group: String, @ViewBuilder button: @escaping () -> some View) -> some View {
        let theme = settings.theme
        return PanelTableRow(header: header) {
            HStack(spacing: theme.spacing(1)) {
                if !header {
                    Image(icon: .hardDrives).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.icon)).accessibilityHidden(true)
                }
                name.truncationMode(.middle).rokanTooltip(tip, when: .truncated)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Text(group).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(group, when: .truncated)
                .frame(maxWidth: .infinity, alignment: .leading)
            HStack(content: button).frame(width: 4 * theme.spacing(6), alignment: .trailing)
        }
    }
}
