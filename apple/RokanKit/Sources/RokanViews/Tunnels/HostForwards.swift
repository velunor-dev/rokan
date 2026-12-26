// The tab "Port forwards" of the firewall page: the forwards of this server, then those of other servers that end here.
// Rows, order, texts and states are those of the core, which also holds the selection. A button may lead to another
// server; the core has told the management page by then what to select there. An action goes to the server whose rows were
// drawn. None is deleted while a change of the firewall runs or waits for its confirmation.
import RokanCore
import RokanKit
import SwiftUI

extension AppModel {
    func perform(_ action: HostForwardAction, on connection: String) {
        if let jump = tunnels.act(connection, action) { follow(jump) }
    }

    func follow(_ jump: ManageJump) {
        manage.jump = (jump.connection, jump.section)
        page = .manage
    }
}

struct TunnelMark: View {
    let dot: TunnelDot

    var body: some View {
        switch dot {
        case .good: StatusDot(state: .ok)
        case .connecting: Spinner()
        case .warning: StatusDot(state: .warn)
        case .alert: StatusDot(state: .alert)
        case .off: StatusDot(state: .offline).accessibilityHidden(true)
        }
    }
}

struct HostForwards: View {
    let connection: String
    let view: HostForwardsView
    let focused: FocusState<HostForwardKey?>.Binding
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    private var theme: Theme { settings.theme }

    var body: some View {
        ForEach(view.banners, id: \.button?.action) { ForwardBanner(connection: connection, banner: $0) }
        if let error = view.error { PanelBanner(title: error, symbol: .warning, alert: true) }
        if view.error == nil && view.rows.isEmpty && view.incoming.isEmpty {
            ContentUnavailableView { theme.emptyStateLabel(L("ui-forwards-empty"), icon: .arrowsLeftRight) }
                .frame(maxWidth: .infinity)
        }
        if !view.rows.isEmpty {
            PanelTableRow(header: true) {
                HStack(spacing: 0) {
                    columns(nil)
                    Color.clear.frame(width: CGFloat(theme.metrics.h28 * 3), height: 0)
                }
            }
            ForEach(view.rows, id: \.key) { row in
                ManageRow(id: row.key, current: row.selected, select: { store.selectForward(row.key) }) {
                    columns(row)
                } actions: {
                    if let route = row.route {
                        IconButton(symbol: .path, label: L("ui-route-title"), size: .inline, action: { window.route = route }, identifier: "fw-forward-route")
                    }
                    if let delete = row.delete {
                        IconButton(symbol: .trash, label: L("manage-firewall-forward-delete"), size: .inline,
                                   action: { app.perform(delete.action, on: connection) }, identifier: "fw-forward-delete")
                            .disabled(store.refused(delete.action))
                    }
                }
                .focused(focused, equals: row.key)
            }
        }
        if !view.incoming.isEmpty { IncomingForwards(connection: connection, view: view) }
    }

    private func columns(_ row: HostForwardRow?) -> some View {
        let small = CGFloat(theme.metrics.h32 * 3) + theme.spacing(1)
        let via = CGFloat(theme.metrics.h40 * 5 + theme.metrics.h32)
        let address = if case .firewall(let forward) = row?.key { forward.toAddress != nil } else { false }
        return HStack(spacing: theme.spacing(1)) {
            cell(L("ui-transfers-protocol"), row?.protocol, 3 * theme.spacing(5))
            cell(L("ui-sec-external"), row?.port, small, mono: true, help: L("ui-tip-fw-external"))
            cell(L("ui-fw-source"), row?.source, small + CGFloat(theme.metrics.h32), mono: true)
            cell(L("ui-sec-dest"), row?.target, .infinity, mono: address)
                .frame(minWidth: CGFloat(theme.metrics.h40 * 2)).layoutPriority(-1)
            cell(L("ui-sec-port"), row?.targetPort, small, mono: true)
            if let row {
                ForwardVia(dot: row.dot, via: row.via, state: row.state).frame(maxWidth: via)
            } else {
                cell(view.labels.via, nil, via)
            }
        }
    }

    private func cell(_ title: String, _ value: String?, _ width: CGFloat, mono: Bool = false, help: String? = nil) -> some View {
        let text = value ?? title
        return Text(verbatim: text).font(Font(theme.font(value == nil ? .small : mono ? .mono : .body)))
            .truncationMode(.middle).rokanTooltip(value == nil ? help ?? title : text, when: value == nil && help != nil ? .always : .truncated)
            .frame(maxWidth: width, alignment: .leading)
    }
}

private struct ForwardVia: View {
    let dot: TunnelDot?
    let via: String
    let state: LatencyValue?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            if let dot { TunnelMark(dot: dot) }
            Text(verbatim: via).layoutPriority(1)
            if let state {
                Text(verbatim: state.text).foregroundStyle(theme.color(state.tone.color)).rokanTooltip(state.text, when: .truncated)
            }
        }
        .font(Font(theme.font(.body)))
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

struct ForwardBanner: View {
    let connection: String
    let banner: HostForwardBanner
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store

    var body: some View {
        PanelBanner(
            title: banner.title, detail: banner.text, symbol: banner.tone == .warning || banner.tone == .alert ? .warning : nil, alert: banner.tone == .alert,
            buttons: banner.button.map { button in
                [BannerButton(title: button.text, enabled: !store.refused(button.action), identifier: "tunnel-banner-action") {
                    app.perform(button.action, on: connection)
                }]
            } ?? []
        )
    }
}

private struct IncomingForwards: View {
    let connection: String
    let view: HostForwardsView
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let service = CGFloat(theme.metrics.h40 * 5)
        let actions = CGFloat(theme.metrics.h28 * 3)
        PanelShell(title: view.labels.incoming, meta: view.labels.readOnly, embedded: true) {} content: {
            PanelTableRow(header: true) {
                Text(verbatim: view.labels.source).frame(maxWidth: .infinity, alignment: .leading)
                Text(verbatim: view.labels.service).frame(maxWidth: service, alignment: .leading)
                Text(verbatim: view.labels.via).frame(maxWidth: .infinity, alignment: .leading)
                Color.clear.frame(width: actions, height: 0)
            }
            ForEach(view.incoming, id: \.key) { row in
                PanelTableRow {
                    Text(verbatim: row.source).rokanTooltip(row.source, when: .truncated).frame(maxWidth: .infinity, alignment: .leading)
                    Text(verbatim: row.service).font(Font(theme.font(.mono))).rokanTooltip(row.service, when: .truncated)
                        .frame(maxWidth: service, alignment: .leading)
                    ForwardVia(dot: row.dot, via: row.via, state: row.state)
                    HStack(spacing: 0) {
                        if let button = row.button {
                            Button(button.text) { app.perform(button.action, on: connection) }
                                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).fixedSize().disabled(store.refused(button.action))
                                .accessibilityHint("\(row.source), \(row.service)")
                                .accessibilityIdentifier("tunnel-incoming-action")
                        }
                    }
                    .frame(width: actions, alignment: .trailing)
                }
            }
        }
    }
}

struct ForwardLines: View {
    let title: String
    let lines: [HostForwardLine]
    let identifier: String
    @Environment(SettingsStore.self) private var settings
    @State private var top = 0

    var body: some View {
        let theme = settings.theme
        let row = CGFloat(theme.metrics.h28)
        let room = CGFloat(theme.metrics.dockMin)
        let last = max(lines.count - Int(room / row), 0)
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            Text(verbatim: title).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(lines.indices, id: \.self) { index in
                            let line = lines[index]
                            HStack(spacing: theme.spacing(1)) {
                                Text(verbatim: line.port).font(Font(theme.font(.mono))).truncationMode(.middle).rokanTooltip(line.port, when: .truncated)
                                Text(verbatim: line.target).truncationMode(.middle).rokanTooltip(line.target, when: .truncated)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                Text(verbatim: line.via).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            }
                            .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text)).lineLimit(1)
                            .frame(height: row)
                            .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                            .accessibilityElement(children: .combine)
                        }
                    }
                    .overlayScrollers()
                }
                .frame(height: min(CGFloat(lines.count) * row, room))
                .focusable(last > 0, interactions: .edit)
                .onMoveCommand { direction in
                    if let next = Array(0...last).neighbour(of: top, moving: direction, vertical: true) {
                        top = next
                        proxy.scrollTo(next, anchor: .top)
                    }
                }
            }
        }
        .accessibilityElement(children: .contain).accessibilityIdentifier(identifier)
    }
}
