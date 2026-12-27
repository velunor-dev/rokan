// One Windows host with the picture of its desktop. The core words what stands in place of a picture and what helps.
// Its icon gives way to a long text.
//
// The buttons stay while their menu is open: a menu closes with its button, and the pointer leaves the card for it.
//
// The clicks belong to the card below its buttons: a second quick click on a button must not open a terminal.
// The inspector that the first click opens can put another card under the second, so a double click opens the chosen host.
// A new picture replaces the old one without a transition.
// shortcut: metrics that find no room are left out from the right by a fixed least width, measure them if one gets cut
import RokanCore
import RokanKit
import SwiftUI

struct DesktopCardView: View {
    let row: HostRow
    let usage: HostUsage?
    let columns: [String]
    let grid: DesktopGrid
    let selected: Bool
    let current: Bool
    let ring: Bool
    let focus: FocusState<DesktopStop?>.Binding
    let actions: HostActions
    let select: @MainActor () -> Void
    let open: @MainActor () -> Void
    @Environment(AppModel.self) private var app
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @State private var menu = false
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        let line = CGFloat(theme.metrics.separator)
        let card = app.desktops.cards[row.id]
        let tile = app.desktops.tile(card, row: row)
        let reading = desktopUsage(usage: usage, status: row.status, columns: columns)
        let active = hovering || menu || selected || current && focus.wrappedValue != nil
        VStack(spacing: 0) {
            picture(card, shown: tile == nil)
            facts(reading.metrics)
        }
        .background(theme.color(.panelRaised))
        .clipShape(shape)
        .overlay {
            shape.strokeBorder(selected ? theme.color(.textTertiary) : theme.edge(theme.elevation.raised), lineWidth: line)
        }
        .contentShape(shape)
        .onTapGesture { NSApp.currentEvent.map { $0.clickCount > 1 } == true ? open() : select() }
        .overlay(alignment: .top) {
            ZStack {
                if let tile {
                    ViewThatFits(in: .vertical) {
                        reason(tile, icon: tile.icon)
                        reason(tile, icon: nil)
                    }
                }
                badges(card, active: active).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .bottomLeading)
                tools.opacity(active ? 1 : 0).allowsHitTesting(active).accessibilityHidden(!active).disabled(!active)
                    .animation(motion.hover, value: active)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
            }
            .padding(theme.spacing(1))
            .frame(height: grid.picture)
        }
        .focusRing(ring, theme: theme, radius: CGFloat(theme.metrics.radiusPanel))
        .onHover { hovering = $0 }
        .accessibilityElement(children: .contain)
        .accessibilityLabel([row.name, row.statusText, system, row.group].filter { !$0.isEmpty }.joined(separator: ", "))
        .accessibilityValue(reading.spoken)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .accessibilityAction(.default, select)
        .accessibilityIdentifier("desktop-\(row.id)")
    }

    private var system: String { columns.contains("os") ? usage?.osShortText ?? "" : "" }

    private func picture(_ card: DesktopCard?, shown: Bool) -> some View {
        let theme = settings.theme
        return ZStack {
            theme.color(.terminal)
            if shown, let image = app.desktops.picture(row.id) {
                Image(decorative: image, scale: 1).resizable().interpolation(.high).scaledToFit()
                    .opacity(card?.stale == true ? 0.4 : 1)
                    .accessibilityHidden(false)
                    .accessibilityLabel(L("desktop-picture", ["host": row.name]))
                    .accessibilityIdentifier("desktop-picture-\(row.id)")
            }
        }
        .frame(height: grid.picture)
        .overlay(alignment: .bottom) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
    }

    private func reason(_ tile: DesktopTile, icon: Icon?) -> some View {
        let theme = settings.theme
        return VStack(spacing: theme.spacing(0)) {
            VStack(spacing: theme.spacing(0)) {
                if tile.busy {
                    Spinner().frame(width: CGFloat(theme.metrics.icon), height: CGFloat(theme.metrics.icon))
                } else if let icon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.h20)).foregroundStyle(theme.color(.textTertiary)).accessibilityHidden(true)
                }
                Text(verbatim: tile.title).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
                    .lineLimit(2)
                    .accessibilityIdentifier("desktop-reason-\(row.id)")
                if let note = tile.note {
                    Group {
                        if tile.failed { ErrorText(text: note, role: .small) }
                        else { Text(verbatim: note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)) }
                    }
                    .lineLimit(3)
                    .accessibilityIdentifier("desktop-note-\(row.id)")
                }
            }
            .multilineTextAlignment(.center)
            .allowsHitTesting(false)
            if let action = tile.action, let label = tile.actionLabel {
                Button(label) { Task { await actions.act(action, on: row, monitor: monitor) } }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    .focusable(current, interactions: .activate)
                    .focused(focus, equals: .button(host: row.id, "action"))
                    .accessibilityIdentifier("desktop-action-\(row.id)")
                    .padding(.top, theme.spacing(0))
            }
        }
        .padding(.horizontal, theme.spacing(1))
    }

    private var tools: some View {
        let theme = settings.theme
        return HStack(spacing: CGFloat(theme.metrics.accentLine)) {
            IconButton(symbol: .terminalWindow, label: L("manage-terminal"), size: .inline, action: { Task { await actions.terminal(row.id) } },
                       identifier: "desktop-terminal-\(row.id)")
                .focused(focus, equals: .button(host: row.id, "terminal"))
            IconButton(symbol: .folder, label: L("desktop-open-files"), size: .inline, action: { Task { await actions.files(row.id) } },
                       identifier: "desktop-files-\(row.id)")
                .focused(focus, equals: .button(host: row.id, "files"))
            RokanMenu(opened: { menu = $0 }) { actions.desktopEntries(row) } label: {
                Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall))
                    .foregroundStyle(theme.color(.icon))
                    .frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
            }
            .focused(focus, equals: .button(host: row.id, "more"))
            .accessibilityLabel(L("ui-more"))
            .accessibilityIdentifier("desktop-more-\(row.id)")
        }
        .padding(CGFloat(theme.metrics.accentLine))
        .floating(radius: CGFloat(theme.metrics.radius))
        .fixedSize()
    }

    @ViewBuilder private func badges(_ card: DesktopCard?, active: Bool) -> some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(0)) {
            if let monitor = card?.picture?.badge, active || monitor.always {
                let label = L("desktop-next-monitor", ["n": String(monitor.at), "total": String(monitor.total)])
                Button { app.desktops.setMonitor(row.id, number: monitor.next) } label: {
                    badge { Label("\(monitor.at) / \(monitor.total)", icon: .monitor) }
                }
                .buttonStyle(PressStyle())
                .focusable(current, interactions: .activate)
                .focused(focus, equals: .button(host: row.id, "monitor"))
                .rokanTooltip(label)
                .accessibilityLabel(label)
                .accessibilityIdentifier("desktop-monitor-\(row.id)")
            }
            if let card, let age = desktopAge(card: card) {
                badge { Text(verbatim: age) }.allowsHitTesting(false).accessibilityIdentifier("desktop-age-\(row.id)")
            }
        }
        .fixedSize()
    }

    private func badge(@ViewBuilder _ content: () -> some View) -> some View {
        let theme = settings.theme
        return content()
            .font(Font(theme.font(.small)).monospacedDigit())
            .foregroundStyle(theme.color(.text))
            .padding(.horizontal, theme.spacing(1))
            .frame(height: CGFloat(theme.metrics.h24))
            .background(theme.color(.panelRaised), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
    }

    private func facts(_ metrics: [DesktopMetric]?) -> some View {
        let theme = settings.theme
        let quiet = theme.color(.textTertiary)
        let small = Font(theme.font(.small)).monospacedDigit()
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                Dot(style: .host(row.status))
                Text(verbatim: row.name).font(Font(theme.font(.body, weight: .semibold))).foregroundStyle(theme.color(.textEmphasis))
                    .lineLimit(1).truncationMode(.middle)
                    .rokanTooltip(row.name, when: .truncated)
                Spacer(minLength: 0)
                if columns.contains("latency"), let usage, !usage.latencyText.isEmpty {
                    Text(verbatim: usage.latencyText).font(small).fixedSize()
                        .foregroundStyle(usage.latencyHigh ? theme.color(.statusWarn) : quiet)
                }
            }
            .frame(height: CGFloat(theme.metrics.h20))
            HStack(spacing: theme.spacing(0)) {
                DistroLogo(id: "windows", size: theme.spacing(2))
                Text(verbatim: [system, row.group].filter { !$0.isEmpty }.joined(separator: " · ")).lineLimit(1)
            }
            .font(small)
            .foregroundStyle(quiet)
            .frame(height: theme.spacing(3))
            .padding(.top, CGFloat(theme.metrics.accentLine))
            if metrics?.isEmpty != true {
                Group {
                    if let metrics {
                        MetricRow(spacing: grid.gap) {
                            ForEach(metrics.prefix(fitting), id: \.id) { metric($0, quiet: quiet, font: small) }
                        }
                    } else {
                        Text(L("desktop-no-metrics")).font(small).foregroundStyle(quiet)
                    }
                }
                .frame(height: CGFloat(theme.metrics.h24))
                .padding(.top, theme.spacing(1))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .padding(EdgeInsets(top: theme.spacing(1), leading: grid.gap, bottom: grid.gap, trailing: grid.gap))
        .accessibilityHidden(true)
    }

    private var fitting: Int {
        max(Int((grid.card.width - grid.gap) / (settings.theme.spacing(5) * 3 + grid.gap)), 1)
    }

    private func metric(_ metric: DesktopMetric, quiet: Color, font: Font) -> some View {
        let theme = settings.theme
        let stale = usage?.stale == true
        let color: ThemeColorName = stale ? .textTertiary : metric.level == .alert ? .textAlert : MonitorDisplay.color(metric.level)
        return VStack(spacing: theme.spacing(0)) {
            HStack(spacing: theme.spacing(0)) {
                Text(verbatim: metric.title).foregroundStyle(quiet)
                Spacer(minLength: 0)
                Text(verbatim: "00%").fontWeight(.medium).fixedSize().hidden().overlay(alignment: .trailing) {
                    Text(verbatim: metric.text).fontWeight(metric.level == .alert ? .semibold : .medium).fixedSize()
                        .foregroundStyle(theme.color(color))
                }
            }
            .font(font)
            .lineLimit(1)
            .frame(height: theme.spacing(3))
            Bar(fraction: metric.permille.map { Double($0) / 1000 },
                color: stale ? .textTertiary : metric.level == .normal ? .data : MonitorDisplay.color(metric.level), height: theme.spacing(0))
        }
        .frame(maxWidth: .infinity)
    }
}

private struct MetricRow: Layout {
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let sizes = subviews.map { $0.sizeThatFits(.unspecified) }
        let natural = sizes.reduce(spacing * CGFloat(sizes.count - 1)) { $0 + $1.width }
        return CGSize(width: proposal.width ?? natural, height: sizes.map(\.height).max() ?? 0)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let widths = subviews.map { $0.sizeThatFits(.unspecified).width }
        let spare = (bounds.width - widths.reduce(spacing * CGFloat(widths.count - 1), +)) / CGFloat(widths.count)
        var x = bounds.minX
        for (subview, width) in zip(subviews, widths) {
            let size = ProposedViewSize(width: max(width + spare, 0), height: bounds.height)
            subview.place(at: CGPoint(x: x, y: bounds.midY), anchor: .leading, proposal: size)
            x += width + spare + spacing
        }
    }
}
