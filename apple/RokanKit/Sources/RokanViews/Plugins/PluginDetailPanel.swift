// The selected plugin. The core decides what it offers and words all of it; groups without content are left out. A host
// opens the page the plugin has there, once it has one. Another plugin starts at the top.
import RokanCore
import RokanKit
import SwiftUI

struct PluginDetailPanel: View {
    @Environment(PluginsStore.self) private var plugins
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls
    private var theme: Theme { settings.theme }

    var body: some View {
        if let detail = plugins.snapshot.detail {
            VStack(spacing: 0) {
                header(detail)
                ScrollView {
                    VStack(spacing: 0) {
                        if !detail.buttons.isEmpty { buttons(detail) }
                        groups(detail)
                    }
                    .overlayScrollers(fade: .panel)
                }
                .id(detail.id)
                .background(theme.color(.panel))
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("plugin-detail")
        }
    }

    private func run(_ id: String, _ command: PluginCommand, host: String? = nil) {
        plugins.update { $0.run(id: id, command: command, host: host) }
    }

    private func header(_ detail: PluginDetail) -> some View {
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Image(plugin: detail.icon).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.icon)).accessibilityHidden(true)
            Text(verbatim: detail.name).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis)).truncationMode(.middle)
                .frame(maxWidth: .infinity, alignment: .leading)
                .rokanTooltip(detail.name, when: .truncated)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("plugin-detail-name")
            PluginMenu(buttons: detail.menu) { run(detail.id, $0) }
            dockControls
        }
    }

    private func buttons(_ detail: PluginDetail) -> some View {
        Flow(spacing: theme.spacing(1)) {
            ForEach(detail.buttons, id: \.command) { button in
                Button { run(detail.id, button.command) } label: {
                    if button.command == .uninstall { Text(verbatim: button.title) }
                    else { Label(button.title, icon: button.command.icon) }
                }
                .disabled(button.blocked != nil)
                .rokanTooltip(button.blocked ?? "")
                .accessibilityIdentifier("plugin-detail-\(button.command)")
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(theme.spacing(2))
    }

    @ViewBuilder private func groups(_ detail: PluginDetail) -> some View {
        if !detail.about.isEmpty {
            DetailGroup(title: L("ui-plugins-about")) { note(detail.about, .textSecondary) }
        }
        if let hosts = detail.hosts, !hosts.rows.isEmpty || hosts.note != nil {
            DetailGroup(title: L("plugin-home-host"), meta: "\(hosts.rows.count)") {
                ForEach(hosts.rows, id: \.host) { self.host($0, of: detail.id) }
                if let text = hosts.note { note(text, .textTertiary, small: true) }
            }
        }
        if !detail.themes.isEmpty {
            DetailGroup(title: L("ui-plugins-themes"), meta: "\(detail.themes.count)") {
                ForEach(detail.themes, id: \.title, content: colors)
            }
        }
        if !detail.commands.isEmpty {
            DetailGroup(title: L("ui-quick"), meta: "\(detail.commands.count)") {
                ForEach(detail.commands.indexed, id: \.offset) { index, command in
                    KeyValueLine(title: command.name, value: command.command, mono: true, identifier: "plugin-command-\(index)", truncation: .tail)
                }
            }
        }
        if !detail.effects.isEmpty {
            DetailGroup(title: detail.effectsTitle) { terms(detail.effects, "plugin-effect") }
        }
        DetailGroup(title: L("ui-plugins-facts")) { terms(detail.facts, "plugin-fact") }
    }

    private func terms(_ terms: [PluginTerm], _ identifier: String) -> some View {
        ForEach(terms.indexed, id: \.offset) { index, term in
            KeyValueLine(title: term.label, value: term.text, mono: term.mono, color: term.warn ? .statusWarn : .text,
                         identifier: "\(identifier)-\(index)", tail: term.note.map { ($0, .textTertiary) })
        }
    }

    @ViewBuilder private func host(_ row: PluginHostRow, of id: String) -> some View {
        let line = ListRow(state: DotState(row.dot), busy: row.busy, text: row.name, meta: row.text, alertMeta: row.alert,
                           trailingInset: CGFloat(theme.metrics.iconSmall) + theme.spacing(1))
        Group {
            if row.open {
                Button {
                    if let jump = app.hostPlugin(row.host, id) { app.follow(jump) }
                } label: {
                    line.overlay(alignment: .trailing) {
                        Image(icon: .caretRight).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.textTertiary))
                            .padding(.trailing, theme.spacing(2)).accessibilityHidden(true)
                    }
                }
                .buttonStyle(.plain)
                .focusable(interactions: .activate)
                .accessibilityHint(L("ui-plugins-open-host"))
            } else {
                line.allowsHitTesting(false)
            }
        }
        .accessibilityLabel(Text(verbatim: [row.name, row.text].filter { !$0.isEmpty }.joined(separator: ", ")))
        .accessibilityIdentifier("plugin-host-\(row.host)")
        if let text = row.note {
            PanelBanner(title: text, symbol: .warning, alert: row.alert, buttons: row.button.map { button in
                [BannerButton(title: button.title, enabled: button.blocked == nil, help: button.blocked, identifier: "plugin-retry-\(row.host)") {
                    run(id, button.command, host: row.host)
                }]
            } ?? [])
        }
        if let raw = row.raw { PanelOutput(text: raw, maxHeight: 5 * CGFloat(theme.metrics.h28)).padding(.horizontal, theme.spacing(2)) }
    }

    private func colors(_ choice: PluginTheme) -> some View {
        HStack(spacing: theme.spacing(0)) {
            Text(verbatim: choice.title).foregroundStyle(theme.color(.textTertiary)).lineLimit(1)
                .rokanTooltip(choice.title, when: .truncated)
                .frame(width: 2 * CGFloat(theme.metrics.h44), alignment: .leading)
            ForEach(choice.colors.indices, id: \.self) { index in
                let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusMark))
                shape.fill(Color(nsColor: Theme.color(hex: choice.colors[index])))
                    .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: CGFloat(theme.metrics.separator)))
                    .frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
            }
            Spacer(minLength: 0)
        }
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h28))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: choice.title))
        .accessibilityIdentifier("plugin-theme-\(choice.title)")
    }

    private func note(_ text: String, _ color: ThemeColorName, small: Bool = false) -> some View {
        Text(verbatim: text)
            .font(Font(theme.font(small ? .small : .body)))
            .foregroundStyle(theme.color(color))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(1))
    }
}
