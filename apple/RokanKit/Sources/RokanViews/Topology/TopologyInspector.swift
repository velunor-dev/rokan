// The selected line of the topology: its forwards, how their tunnel is, and what can be done about it. The core puts it all
// together. The two directions may have one title, so their groups are told apart by their place. The buttons of a forward
// take the place of its source under the pointer and with the focus, as there is no room for both. A screen reader finds them
// as actions of the forward. The source has no tooltip, which would lie under those of the buttons: that of the target shows
// both as soon as one of them is cut.
import RokanCore
import RokanKit
import SwiftUI

struct TopologyInspector: View {
    let detail: TopologyDetail
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                ForwardTitle(dot: detail.dot, title: detail.title).accessibilityIdentifier("topology-detail-title")
                Spacer(minLength: 0)
                dockControls
            }
            .foregroundStyle(theme.color(.textEmphasis))
            .padding(.leading, theme.spacing(3)).padding(.trailing, theme.spacing(0))
            .frame(height: CGFloat(theme.metrics.h44))
            HStack(spacing: theme.spacing(1)) {
                Button { app.tunnels.update { $0.openBetween(entry: detail.add.entry, target: detail.add.target) } } label: {
                    Label(L("ui-sec-add-forward"), icon: .plus)
                }
                .accessibilityIdentifier("topology-add")
                if let route = detail.route {
                    Button { window.route = route } label: { Label(L("ui-route-title"), icon: .path) }.accessibilityIdentifier("topology-route")
                }
                Spacer(minLength: 0)
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
            .padding(.horizontal, theme.spacing(3))
            .frame(height: CGFloat(theme.metrics.h44))
            .hairlineBelow()
            ScrollView {
                VStack(spacing: 0) {
                    if let banner = detail.banner { ForwardBanner(connection: detail.connection, banner: banner) }
                    ForEach(detail.groups.indexed, id: \.offset) { _, group in
                        DetailGroup(title: group.title, meta: String(group.rows.count), expansionRows: group.rows.count) {
                            VStack(spacing: 0) { ForEach(group.rows, id: \.self) { TopologyForwardRow(row: $0) } }
                        }
                    }
                    ForwardFacts(sections: detail.sections)
                }
                .environment(\.strongHeadings, true)
                .overlayScrollers(fade: .panel)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("topology-detail")
    }
}

private struct TopologyForwardRow: View {
    let row: TopologyForward
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var hovered = false
    @State private var cutTarget = false
    @State private var cutSource = false
    @FocusState private var focused: Bool

    var body: some View {
        let theme = settings.theme
        let shown = hovered || focused
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                HStack(spacing: theme.spacing(1)) {
                    if let dot = row.dot, dot != .good { TunnelMark(dot: dot) }
                    Text(verbatim: row.port).font(Font(theme.font(.mono))).fixedSize()
                    Text(verbatim: "→").foregroundStyle(theme.color(.textTertiary)).accessibilityHidden(true)
                    Text(verbatim: row.target).font(Font(theme.font(.mono))).truncationMode(.middle).truncation($cutTarget)
                        .rokanTooltip(cutTarget || cutSource ? "\(row.target) · \(row.source)" : "")
                        .layoutPriority(1)
                    Spacer(minLength: 0)
                }
                .foregroundStyle(theme.color(.text))
                .accessibilityElement(children: .combine)
                .accessibilityValue([row.source, row.state?.text].compactMap(\.self).joined(separator: ", "))
                .accessibilityAction(named: Text(row.show.text)) { run(row.show) }
                .accessibilityActions { if let delete = row.delete, !store.refused(delete.action) { Button(delete.text) { run(delete) } } }
                .accessibilityIdentifier("topology-forward")
                ZStack(alignment: .trailing) {
                    Text(verbatim: row.source).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .truncationMode(.middle).truncation($cutSource).opacity(shown ? 0 : 1).accessibilityHidden(true)
                    HStack(spacing: 0) {
                        IconButton(symbol: .arrowSquareOut, label: row.show.text, size: .inline, action: { run(row.show) }, identifier: "topology-forward-show")
                        if let delete = row.delete {
                            IconButton(symbol: .trash, label: delete.text, size: .inline, action: { run(delete) }, identifier: "topology-forward-delete")
                                .disabled(store.refused(delete.action))
                        }
                    }
                    .rowActions(shown)
                }
            }
            .frame(height: CGFloat(theme.metrics.h28))
            if let state = row.state {
                Text(verbatim: state.text).font(Font(theme.font(.small))).foregroundStyle(theme.color(state.tone.color)).lineLimit(nil)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.bottom, theme.spacing(0))
                    .accessibilityHidden(true)
            }
        }
        .lineLimit(1)
        .font(Font(theme.font(.body)))
        .focused($focused)
        .padding(.horizontal, theme.spacing(3))
        .background(hovered ? theme.color(.hoverRow) : .clear)
        .hairlineBelow()
        .onHover { hovered = $0 }
    }

    private func run(_ button: HostForwardButton) {
        app.perform(button.action, on: row.connection)
    }
}
