// The selected forward in the inspector of the management page. The one of the topology shares its title and its facts.
import RokanCore
import RokanKit
import SwiftUI

struct ForwardInspector: View {
    let connection: String
    let detail: HostForwardDetail
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    var body: some View {
        let theme = settings.theme
        if detail.route != nil || detail.delete != nil {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                if let route = detail.route {
                    Button { window.route = route } label: { Label(L("ui-route-title"), icon: .path) }
                        .accessibilityIdentifier("tunnel-route")
                }
                if let delete = detail.delete {
                    Button { app.perform(delete.action, on: connection) } label: { Label(delete.text, icon: .trash) }
                        .disabled(store.refused(delete.action))
                        .accessibilityIdentifier("tunnel-delete")
                }
                Spacer(minLength: 0)
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
        }
        if let banner = detail.banner { ForwardBanner(connection: connection, banner: banner) }
        ForwardFacts(sections: detail.sections)
    }
}

struct ForwardTitle: View {
    let dot: TunnelDot?
    let title: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        if let dot {
            TunnelMark(dot: dot)
        } else {
            Image(icon: .arrowsLeftRight).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
        }
        Text(verbatim: title).font(Font(theme.font(.title))).lineLimit(1).truncationMode(.middle).rokanTooltip(title, when: .truncated)
    }
}

struct ForwardFacts: View {
    let sections: [HostForwardSection]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        ForEach(sections, id: \.title) { section in
            DetailGroup(title: section.title, meta: section.note, expansionRows: section.facts.count) {
                VStack(spacing: 0) {
                    ForEach(section.facts, id: \.label) { fact in
                        KeyValueLine(title: fact.label, value: [fact.value.text, fact.note].compactMap(\.self).joined(separator: " · "),
                                     mono: fact.code, color: fact.value.tone.color, identifier: "tunnel-fact")
                    }
                }
                .padding(.horizontal, theme.spacing(3))
            }
        }
    }
}
