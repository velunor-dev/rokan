// The parts between the fields and the footer. The table takes the height that is left and scrolls inside, its header
// stays. A click and the arrow keys move its current row, which shows while the table has the focus. An empty table takes
// no focus, so a dialog that opens does not begin with a selected row. In a narrow dialog the columns of the address and
// the network give way, their tooltips have the whole text.
import RokanCore
import RokanKit
import SwiftUI

struct RouteCards: View {
    let cards: [RouteCard]
    let selected: RouteSide
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @FocusState private var focused: RouteSide?

    var body: some View {
        HStack(spacing: settings.theme.spacing(1)) {
            ForEach(cards, id: \.side) { card in
                RouteCardButton(card: card, selected: card.side == selected, focused: $focused)
            }
        }
        .onMoveCommand { direction in
            guard let side = cards.map(\.side).neighbour(of: selected, moving: direction) else { return }
            app.route.update { $0.select(side: side) }
            focused = side
        }
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(.isTabBar)
    }
}

private struct RouteCardButton: View {
    let card: RouteCard
    let selected: Bool
    let focused: FocusState<RouteSide?>.Binding
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radiusPanel)
        let shape = RoundedRectangle(cornerRadius: radius)
        let title = L(card.side == .out ? "route-out" : "route-back")
        let action = card.installing ? nil : card.action
        let busy = card.busy || card.installing
        let parts = [card.failure ?? card.text, card.loss].compactMap(\.self).joined(separator: " · ")
        HStack(spacing: theme.spacing(1)) {
            Button { app.route.update { $0.select(side: card.side) } } label: {
                HStack(spacing: theme.spacing(1)) {
                    VStack(alignment: .leading, spacing: 0) {
                        HStack(spacing: theme.spacing(1)) {
                            Text(title).font(Font(theme.font(.body, weight: .semibold)))
                                .foregroundStyle(theme.color(selected ? .textEmphasis : .text))
                            if !card.method.isEmpty { Mark(text: card.method) }
                        }
                        caption(theme).font(Font(theme.font(.small))).numeric().rokanTooltip(parts, when: .truncated)
                    }
                    Spacer(minLength: 0)
                    if busy { Spinner() }
                    Text(card.value).font(Font(theme.font(.title))).numeric().foregroundStyle(theme.color(.textEmphasis)).fixedSize()
                }
                .lineLimit(1)
                .padding(.leading, theme.spacing(2))
                .padding(.trailing, action == nil ? theme.spacing(2) : 0)
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .focused(focused, equals: card.side)
            .accessibilityLabel([title, card.method, parts, card.value].filter { !$0.isEmpty }.joined(separator: ", "))
            .accessibilityValue(busy ? L("ui-in-progress") : "")
            .accessibilityAddTraits(selected ? .isSelected : [])
            .accessibilityIdentifier(card.side == .out ? "route-card-out" : "route-card-back")
            if let action {
                RouteActionButton(action: action, side: card.side, direction: title).padding(.trailing, theme.spacing(2))
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: CGFloat(theme.metrics.h56))
        .background {
            if selected {
                shape.fill(theme.color(.selectionNav)).raised(.selected, radius: radius)
            } else {
                shape.fill(hovering ? theme.color(.hoverRow) : .clear)
                    .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: CGFloat(theme.metrics.separator)))
            }
        }
        .onHover { hovering = $0 }
        .animation(motion.hover, value: hovering)
    }

    private func caption(_ theme: Theme) -> Text {
        let quiet = theme.color(selected ? .textSecondary : .textTertiary)
        let text = Text(card.failure ?? card.text).foregroundStyle(card.error || card.failure != nil ? theme.color(.statusAlert) : quiet)
        guard let loss = card.loss else { return text }
        return text + Text(verbatim: " · ").foregroundStyle(quiet) + Text(loss).foregroundStyle(theme.color(.statusWarn))
    }
}

struct RouteHintLine: View {
    let hint: RouteHint?
    let side: RouteSide
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            if let hint {
                Image(icon: hint.warning ? .warning : .info).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                Text(hint.text).font(Font(theme.font(.small))).fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("route-hint")
                if let action = hint.action { RouteActionButton(action: action, side: side) }
            }
        }
        .foregroundStyle(theme.color(hint?.warning == true ? .statusWarn : .textSecondary))
        .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h24), alignment: .leading)
        .onChange(of: hint?.text, initial: true) { _, text in
            if let text { AccessibilityNotification.Announcement(text).post() }
        }
    }
}

struct RouteTable: View {
    let rows: [RouteRow]
    @Environment(SettingsStore.self) private var settings
    @State private var current = 0
    @FocusState private var focused: Bool

    var body: some View {
        let theme = settings.theme
        let shown = min(current, rows.count - 1)
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        VStack(spacing: 0) {
            RouteTableRow(row: nil)
            ScrollViewReader { proxy in
                let pick = { (index: Int) in
                    current = index
                    focused = true
                    proxy.scrollTo(rows[index].hop)
                }
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(Array(rows.enumerated()), id: \.element.hop) { index, row in
                            let selected = focused && index == shown
                            RouteTableRow(row: row, selected: selected)
                                .onTapGesture { pick(index) }
                                .accessibilityAction { pick(index) }
                                .accessibilityAddTraits(selected ? .isSelected : [])
                        }
                    }
                    .overlayScrollers()
                }
                .focusable(!rows.isEmpty, interactions: .edit)
                .focused($focused)
                .focusEffectDisabled()
                .onMoveCommand { direction in
                    if let next = Array(rows.indices).neighbour(of: shown, moving: direction, vertical: true) { pick(next) }
                }
            }
        }
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: CGFloat(theme.metrics.separator)))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("route-table")
    }
}

private struct RouteTableRow: View {
    let row: RouteRow?
    var selected = false
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let time = 2 * CGFloat(metrics.h36)
        PanelTableRow(header: row == nil, dense: true, selected: selected) {
            text("route-column-hop", row?.hop).frame(width: 3 * CGFloat(metrics.h20), alignment: .leading)
            HStack(spacing: theme.spacing(1)) {
                text("route-column-address", row?.address, row?.silent == true ? .textTertiary : .text)
                    .font(Font(row?.silent == false ? theme.font(.mono, weight: row?.end == true ? .semibold : .regular) : theme.font(row == nil ? .small : .body)))
                    .rokanTooltip(row?.address ?? "", when: .truncated)
                if let row, row.others > 0 { Mark(text: "+\(row.others)").rokanTooltip(row.addresses) }
            }
            .frame(maxWidth: 4 * CGFloat(metrics.h44), alignment: .leading)
            HStack(spacing: theme.spacing(1)) {
                text("route-column-network", row?.network).rokanTooltip(row?.network ?? "", when: .truncated)
                if row?.end == true { Mark(text: L("ui-route-end")) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            text("route-column-loss", row?.loss, row?.lossWarning == true ? .statusWarn : row?.lossless == true ? .textTertiary : .text)
                .frame(width: 2 * CGFloat(metrics.h28), alignment: .trailing)
            text("route-column-average", row?.average, .text).frame(width: time, alignment: .trailing)
            text("route-column-min", row?.min).frame(width: time, alignment: .trailing)
            text("route-column-max", row?.max).frame(width: time, alignment: .trailing)
            text("route-column-jitter", row?.jitter).frame(width: time, alignment: .trailing)
        }
        .fontWeight(row?.end == true ? .semibold : nil)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(spoken)
        .accessibilityHint(row?.addresses ?? "")
        .accessibilityIdentifier("route-row-\(row?.hop ?? "header")")
    }

    private var spoken: String {
        let columns = [
            ("route-column-hop", row?.hop), ("route-column-address", row?.address), ("route-column-network", row?.network),
            ("route-column-loss", row?.loss), ("route-column-average", row?.average),
        ]
        guard row != nil else { return columns.map { L($0.0) }.joined(separator: ", ") }
        let read = columns.compactMap { id, value in value.flatMap { $0.isEmpty ? nil : "\(L(id)) \($0)" } }
        return (read + (row?.end == true ? [L("ui-route-end")] : [])).joined(separator: ", ")
    }

    private func text(_ title: String, _ value: String?, _ color: ThemeColorName = .textTertiary) -> some View {
        Text(value ?? L(title))
            .foregroundStyle(settings.theme.color(row == nil ? .textTertiary : row?.end == true && color != .statusWarn ? .textEmphasis : color))
    }
}

struct RouteNetworksLine: View {
    let networks: RouteNetworks
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            switch networks.state {
            case .missing:
                Text(networks.text)
                download("ui-route-download")
            case .downloading:
                Spinner()
                Text(networks.text).numeric()
            case .failed:
                ErrorText(text: networks.text, role: .small)
                download("ui-retry")
            case .ready:
                if let url = URL(string: "https://db-ip.com/") { Link(networks.text, destination: url) }
            }
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(.textTertiary))
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: CGFloat(theme.metrics.h24))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("route-networks")
    }

    private func download(_ title: String) -> some View {
        Button(L(title)) { app.route.update { $0.downloadNetworks() } }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .accessibilityIdentifier("route-download")
    }
}
