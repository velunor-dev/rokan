// Detail for the selected forward. A remote bind is a request and the server controls reachability.
// The connection time belongs to the current run and can change on reconnect. Copy the displayed address
// through ForwardActions so menu availability still applies.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct ForwardDetailModel {
    let id: String
    var title: String
    var details: ForwardDetails
    var showsOpen: Bool
    var canOpen: Bool
    var canCopy: Bool
    var kind: String
    var isOn: Bool
    var download: String
    var upload: String
    var dot: DotStyle
    var chart: Chart?
    var speed: String
    let started: Int64?
    let actions: ForwardActions

    init(row: ForwardRow, actions: ForwardActions) {
        let store = actions.store
        let menu = store.menu(row.id)
        let enabled = { (action: ForwardAction) in menu.contains { $0.action == action && $0.enabled } }
        id = row.id
        title = row.title
        details = store.details(row.id)
        showsOpen = menu.contains { $0.action == .openInBrowser }
        canOpen = enabled(.openInBrowser)
        canCopy = enabled(.copyAddress)
        dot = Self.dot(row.state)
        let first = row.receivedRates.firstIndex { $0 != nil } ?? 0
        let series = { (rates: [UInt64?], color: ThemeColorName) in
            [Chart.Series(values: rates.dropFirst(first).map { $0.map { Double($0) } }, color: color, dashed: false)]
        }
        chart = row.receivedRates.isEmpty
            ? nil : Chart.recent(above: series(row.receivedRates, .textSecondary), below: series(row.sentRates, .statusInfo))
        speed = row.speed
        kind = ForwardTable.Coordinator.tag(row.kind)
        isOn = row.state != .stopped
        download = row.receivedRates.last.flatMap { $0 }.map { rate(bytesPerSecond: $0) } ?? ""
        upload = row.sentRates.last.flatMap { $0 }.map { rate(bytesPerSecond: $0) } ?? ""
        started = row.since
        self.actions = actions
    }

    static func dot(_ state: ForwardState) -> DotStyle {
        switch state {
        case .running: .filled(.statusOk)
        case .starting, .reconnecting: .spinner
        case .failed: .filled(.statusWarn)
        case .stopped: .hollow(.textTertiary)
        }
    }

    func perform(_ action: ForwardAction) {
        if action == .copyAddress {
            actions.copy(id, details.address)
        } else {
            actions.perform(action, id)
        }
    }
}

struct ForwardDetailPanel: View {
    @Environment(ForwardsStore.self) private var forwards
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.urlOpener) private var opener

    var body: some View {
        if let row = ForwardsPageModel(forwards: forwards, window: window, confirmer: confirmer).detailRow {
            let actions = ForwardActions(
                store: forwards, window: window, status: window.forwardsStatus, confirmer: confirmer,
                pasteboard: pasteboard, opener: opener
            )
            ForwardDetail(model: ForwardDetailModel(row: row, actions: actions))
        }
    }
}

struct ForwardDetail: View {
    let model: ForwardDetailModel
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @Environment(\.dockControls) private var dockControls

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let box = RoundedRectangle(cornerRadius: CGFloat(metrics.radius))
        let smallMono = Font.system(size: CGFloat(metrics.caption), design: .monospaced)
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Toggle(model.title, isOn: Binding(get: { model.actions.store.pendingSwitches[model.id] ?? model.isOn }, set: { model.perform($0 ? .start : .stop) }))
                    .toggleStyle(RokanToggle()).labelsHidden()
                    .accessibilityIdentifier("forward-detail-toggle")
                Text(model.title)
                    .font(Font(theme.font(.title)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .rokanTooltip(model.title, when: .truncated)
                Mark(text: model.kind)
                IconButton(
                    icon: .pencilSimple, color: .textSecondary, labelID: "ui-host-action-edit", identifier: "forward-detail-edit"
                ) {
                    model.perform(.edit)
                }
                RokanMenu {
                    MenuEntry(title: L("ui-delete") + "…", icon: .trash, danger: true, identifier: "forward-detail-delete") { model.perform(.delete) }
                } label: {
                    Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more"))
                }
                .accessibilityIdentifier("forward-detail-more")
                dockControls
            }
            if model.actions.window.maximized.contains("forwards"), let error = model.actions.window.forwardsStatus.error {
                ErrorText(text: error)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
                    .accessibilityIdentifier("forwards-error")
            }
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: theme.spacing(2)) {
                    HStack(spacing: theme.spacing(1)) {
                        Text(model.details.address)
                            .font(smallMono)
                            .foregroundStyle(theme.color(.text))
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .textSelection(.enabled)
                            .rokanTooltip(model.details.address, when: .truncated)
                            .padding(.horizontal, theme.spacing(2))
                            .frame(maxWidth: .infinity, minHeight: CGFloat(metrics.h32), alignment: .leading)
                            .background(theme.color(.background), in: box)
                            .overlay(box.strokeBorder(theme.color(.border), lineWidth: CGFloat(metrics.separator) / displayScale))
                        IconButton(
                            icon: .copy, color: model.canCopy ? .textSecondary : .textTertiary, boxed: true,
                            labelID: "ui-host-action-copy-address", identifier: "forward-detail-copy"
                        ) {
                            model.perform(.copyAddress)
                        }
                        .id(model.id)
                        .disabled(!model.canCopy)
                        if model.showsOpen {
                            IconButton(icon: .globe, color: .textSecondary, labelID: "ui-forward-action-open", identifier: "forward-detail-open") {
                                model.perform(.openInBrowser)
                            }
                            .disabled(!model.canOpen)
                            .rokanTooltip(L("ui-forward-action-open"))
                            .accessibilityLabel(L("ui-forward-action-open"))
                            .accessibilityIdentifier("forward-detail-open")
                        }
                    }
                    if let reason = model.details.reason {
                        Text(reason)
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.statusWarn))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let chart = model.chart {
                        DetailGroup(title: L("ui-forward-traffic-history")) {
                            let peak = UInt64(exactly: chart.top.rounded()) ?? UInt64.max
                            HStack(spacing: theme.spacing(1)) {
                                VStack(alignment: .trailing) {
                                    Text(rate(bytesPerSecond: peak))
                                    Spacer()
                                    Text("0")
                                    Spacer()
                                    Text(rate(bytesPerSecond: peak))
                                }
                                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                                ChartBox(chart: chart, label: L("ui-forward-traffic-history"), value: model.speed, identifier: "forward-detail-traffic")
                            }
                            .frame(height: CGFloat(metrics.chartHeight))
                            HStack {
                                Label(L("ui-transfers-download") + " " + model.download, icon: .minus).foregroundStyle(theme.color(.textSecondary))
                                Label(L("ui-transfers-upload") + " " + model.upload, icon: .minus).foregroundStyle(theme.color(.statusInfo))
                            }.font(smallMono).imageScale(.small)
                        }
                    }
                    separator
                    DetailGroup(title: L("ui-forwards-detail")) {
                        ForEach(model.details.lines, id: \.id) { line in
                            if line.id == "since", let started = model.started {
                                SecondClock { now in
                                    let seconds = UInt64(max(0, now.timeIntervalSince1970 - Double(started)))
                                    KeyValueLine(title: line.title, value: duration(secs: seconds), identifier: "forward-detail-since")
                                }
                            } else {
                                KeyValueLine(title: line.title, value: line.value, mono: line.mono, identifier: "forward-detail-\(line.id)")
                            .rokanTooltip(line.id == "access" ? L("ui-tip-forward-access") : "")
                            }
                        }
                    }
                    if let open = model.details.open {
                        separator
                        list(open, identifier: "forward-detail-connections", font: smallMono) {
                            ForEach(Array(model.details.connections.enumerated()), id: \.offset) { _, connection in
                                GridRow {
                                    Text(connection.opened)
                                        .foregroundStyle(theme.color(.textTertiary))
                                        .frame(height: CGFloat(metrics.h28))
                                    Text(connection.client)
                                        .truncationMode(.middle)
                                        .rokanTooltip(connection.client, when: .truncated)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                    Text(connection.traffic).foregroundStyle(theme.color(.textTertiary))
                                }
                            }
                        }
                    }
                    if !model.details.events.isEmpty {
                        separator
                        list(L("ui-forward-detail-events"), identifier: "forward-detail-events", font: Font(theme.font(.body))) {
                            ForEach(Array(model.details.events.enumerated()), id: \.offset) { _, event in
                                GridRow {
                                    Text(event.time)
                                        .font(smallMono)
                                        .foregroundStyle(theme.color(.textTertiary))
                                        .frame(height: CGFloat(metrics.h28))
                                    Text(event.text)
                                        .rokanTooltip(event.text, when: .truncated)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, theme.spacing(3))
                .padding(.vertical, theme.spacing(2))
                .overlayScrollers(fade: .panel)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("forward-detail")
    }

    private func list<Rows: View>(_ title: String, identifier: String, font: Font, @ViewBuilder rows: () -> Rows) -> some View {
        let theme = settings.theme
        return DetailGroup(title: title) {
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(2), verticalSpacing: 0) {
                rows()
            }
            .font(font)
            .foregroundStyle(theme.color(.text))
            .lineLimit(1)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private var separator: some View {
        Rectangle()
            .fill(settings.theme.color(.separator))
            .frame(height: CGFloat(settings.theme.metrics.separator) / displayScale)
    }
}
