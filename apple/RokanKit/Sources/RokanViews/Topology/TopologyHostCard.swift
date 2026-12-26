// What stands on the ground of the topology: the card of a host, the label of a line, the chip of a host without a line, and
// the dot from which a forward is drawn. Cards, labels and chips are buttons; the focus lies with the graph and with the tray,
// which tell them whether they have it. A server that is not saved cannot be chosen, so its card is no button.
//
// What is dimmed still covers the ground, or its dots would run through the text.
import RokanCore
import RokanKit
import SwiftUI

struct TopologyFace: ViewModifier {
    let radius: CGFloat
    let fill: ThemeColorName
    var ring: ThemeColorName?
    var strong = false
    var lifted = false
    var dimmed = false
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: radius)
        let line = CGFloat(theme.metrics.separator), unit = CGFloat(theme.metrics.scale), dark = theme.color(.terminal)
        content
            .background {
                shape.fill(theme.color(fill))
                    .background { if lifted && !strong { shape.stroke(dark.opacity(0.75), lineWidth: line) } }
                    .shadow(color: lifted ? dark.opacity(0.24) : .clear, radius: 3 * unit, y: 2 * unit)
            }
            .overlay {
                shape.strokeBorder(ring.map(theme.color) ?? theme.edge(theme.elevation.raised), lineWidth: strong ? 1.5 * line : line)
                    .allowsHitTesting(false)
            }
            .opacity(dimmed ? TopologyMetrics.dimmed : 1)
            .background { if dimmed { shape.fill(theme.color(.background)) } }
            .contentShape(shape)
    }
}

struct TopologyCard: View {
    let id: String
    let host: TopologyHost
    let metrics: TopologyMetrics
    let current: Bool
    let target: Bool
    let dimmed: Bool
    let action: () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radiusPanel)
        Group {
            if host.connection == nil { face } else { Button(action: action) { face }.buttonStyle(PressStyle()).focusable(false) }
        }
        .focusRing(current, theme: theme, radius: radius)
        .modifier(TopologyVoice(id: id, host: host))
    }

    private var face: some View {
        let theme = settings.theme
        let fill: ThemeColorName = host.selected ? .selectionRow : .panelRaised
        return HStack(spacing: 10 * metrics.scale) {
            DistroLogo(id: host.os, size: CGFloat(theme.metrics.icon), fallback: .terminalWindow)
                .frame(width: metrics.tile, height: metrics.tile)
                .background(theme.color(host.selected ? .selectionSegment : .control), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                .overlay(alignment: .bottomTrailing) {
                    StatusDot(state: host.connected ? .ok : .offline)
                        .background(Circle().fill(theme.color(fill)).padding(-CGFloat(theme.metrics.accentLine)))
                        .offset(x: metrics.halo, y: metrics.halo)
                }
            VStack(alignment: .leading, spacing: 0) {
                Text(verbatim: host.name).font(Font(theme.font(.body, weight: .semibold))).foregroundStyle(theme.color(.textEmphasis))
                    .truncationMode(.middle).rokanTooltip(host.name, when: .truncated)
                    .frame(height: 18 * metrics.scale)
                Text(verbatim: host.note).font(Font(theme.topologyNote())).foregroundStyle(theme.color(host.selected ? .textSelected : .textTertiary))
                    .rokanTooltip(host.note, when: .truncated)
                    .frame(height: metrics.note)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .lineLimit(1)
        .padding(.horizontal, 10 * metrics.scale)
        .frame(width: metrics.host.width, height: metrics.host.height)
        .modifier(TopologyFace(radius: CGFloat(theme.metrics.radiusPanel), fill: fill, ring: host.selected || target ? .textEmphasis : nil,
                               strong: host.selected || target, lifted: true, dimmed: dimmed))
    }
}

private struct TopologyVoice: ViewModifier {
    let id: String
    let host: TopologyHost
    @Environment(AppModel.self) private var app

    func body(content: Content) -> some View {
        let voice = content
            .accessibilityElement(children: host.connection == nil ? .ignore : .combine)
            .accessibilityLabel(host.name)
            .accessibilityValue(host.note.isEmpty ? L(host.connected ? "ui-host-status-connected" : "ui-host-status-idle") : host.note)
            .accessibilityAddTraits(host.selected ? .isSelected : [])
            .accessibilityIdentifier("topology-host-\(id)")
        if host.canForward {
            voice.accessibilityAction(named: Text(L("ui-host-action-forward-to"))) { app.tunnels.update { $0.openBetween(entry: id, target: nil) } }
        } else {
            voice
        }
    }
}

struct TopologyLabel: View {
    let link: TopologyLink
    let box: CGFloat
    let area: Path
    let metrics: TopologyMetrics
    let current: Bool
    let hovered: Bool
    let dimmed: Bool
    let action: () -> Void
    @Environment(SettingsStore.self) private var settings

    private static func icon(_ link: TopologyLink) -> Icon? { link.tone != nil ? .warning : link.direct ? nil : .lock }

    static func measure(_ link: TopologyLink, theme: Theme, metrics: TopologyMetrics) -> (box: CGFloat, note: CGFloat) {
        func width(_ text: String, _ font: NSFont) -> CGFloat { (text as NSString).size(withAttributes: [.font: font]).width }
        func even(_ width: CGFloat) -> CGFloat { 2 * (width / 2).rounded(.up) }
        let gap = theme.spacing(0)
        let icon = icon(link) == nil ? 0 : metrics.chipIcon + gap
        let transport = link.transport.map { gap + width($0, theme.topologyNote(.semibold)) } ?? 0
        let box = even(2 * theme.spacing(1) + icon + width(link.way, theme.font(.small, weight: .semibold)) + transport)
        guard let state = link.state else { return (box, 0) }
        let spinner = link.dot == .connecting ? metrics.spinner + gap : 0
        return (box, even(width(state.text, theme.topologyNote()) + spinner))
    }

    var body: some View {
        let theme = settings.theme
        let tone = link.tone, radius = CGFloat(theme.metrics.radius)
        Button(action: action) {
            VStack(spacing: metrics.noteGap) {
                HStack(spacing: theme.spacing(0)) {
                    if let icon = Self.icon(link) {
                        Image(icon: icon).glyph(metrics.chipIcon)
                            .foregroundStyle(theme.color(tone ?? (link.selected ? .textSelected : .textTertiary)))
                    }
                    Text(verbatim: link.way).font(Font(theme.font(.small, weight: link.selected ? .semibold : .regular)))
                        .foregroundStyle(theme.color(link.selected ? .textEmphasis : .text))
                    if let transport = link.transport {
                        Text(verbatim: transport).font(Font(theme.topologyNote(link.selected ? .semibold : .regular)))
                            .foregroundStyle(theme.color(link.selected ? .textSelected : .textTertiary))
                    }
                }
                .fixedSize()
                .frame(width: box, height: metrics.chip)
                .modifier(TopologyFace(radius: radius, fill: link.selected ? .selectionRow : hovered ? .hoverRow : .panelRaised,
                                       ring: tone ?? (link.selected ? .textEmphasis : nil), strong: link.selected && tone == nil, dimmed: dimmed))
                .focusRing(current, theme: theme, radius: radius)
                if let state = link.state {
                    HStack(spacing: theme.spacing(0)) {
                        if link.dot == .connecting { Spinner().frame(width: metrics.spinner, height: metrics.spinner) }
                        Text(verbatim: state.text)
                    }
                    .font(Font(theme.topologyNote()))
                    .foregroundStyle(theme.color(tone ?? (link.selected ? .text : .textTertiary)))
                    .fixedSize()
                    .frame(height: metrics.note)
                    .opacity(dimmed ? TopologyMetrics.dimmed : 1)
                }
            }
            .contentShape(area)
        }
        .buttonStyle(.plain)
        .focusable(false)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(link.spoken)
        .accessibilityAddTraits(link.selected ? .isSelected : [])
        .accessibilityIdentifier("topology-link-\(link.key.a)-\(link.key.b)\(link.key.direct ? "-direct" : "")")
    }
}

struct TopologyChip: View {
    let id: String
    let host: TopologyHost
    let current: Bool
    let target: Bool
    let dimmed: Bool
    let action: () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radius)
        Button(action: action) {
            HStack(spacing: theme.spacing(1)) {
                DistroLogo(id: host.os, size: CGFloat(theme.metrics.iconSmall), fallback: .terminalWindow)
                Text(verbatim: host.name).font(Font(theme.font(.small))).foregroundStyle(theme.color(host.connected ? .textEmphasis : .textTertiary))
                StatusDot(state: host.connected ? .ok : .offline)
            }
            .fixedSize()
            .padding(.horizontal, theme.spacing(1) + CGFloat(theme.metrics.accentLine))
            .frame(height: CGFloat(theme.metrics.h28))
            .modifier(TopologyFace(radius: radius, fill: host.selected ? .selectionRow : .panelRaised, ring: host.selected || target ? .textEmphasis : nil,
                                   strong: host.selected || target, dimmed: dimmed))
        }
        .buttonStyle(PressStyle())
        .focusable(false)
        .focusRing(current, theme: theme, radius: radius)
        .modifier(TopologyVoice(id: id, host: host))
    }
}

struct TopologyDot: View {
    let metrics: TopologyMetrics
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Image(icon: .plus).glyph(metrics.chipIcon).foregroundStyle(theme.color(.background))
            .frame(width: metrics.dot, height: metrics.dot)
            .background(theme.color(.buttonPrimary), in: Circle())
            .padding(metrics.halo)
            .background(theme.color(.background), in: Circle())
            .contentShape(Circle())
            .accessibilityHidden(true)
    }
}
