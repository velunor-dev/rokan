// All plugins: those the catalog offers, those on the connected hosts and those of this computer. The core lists, counts and
// words them. The summary column goes first: when the window is so narrow that the sidebar is a rail, or the centre has no
// room for it. The shell presents the dialogs, because the management page of a host asks for them too.
import RokanCore
import RokanKit
import SwiftUI

public struct PluginsPage: View {
    @Environment(PluginsStore.self) private var plugins
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    public init() {}

    public var body: some View {
        let theme = settings.theme
        let view = plugins.snapshot
        let least = PluginsTable.widths(0, theme: theme, narrow: true)
        let need = least.reduce(0, +) + CGFloat(least.count - 2) * theme.spacing(1) + 2 * theme.spacing(2)
        VStack(spacing: 0) {
            toolbar(view)
            if let empty = view.empty {
                PluginsCatalogNote()
                if view.query.isEmpty {
                    Text(empty).foregroundStyle(theme.color(.textTertiary)).frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityIdentifier("plugins-empty")
                } else {
                    NoMatches(title: empty, page: "plugins") { plugins.update { $0.setQuery(query: "") } }
                }
            } else {
                PluginsTable(rows: view.rows, selected: view.selected)
            }
        }
        .font(Font(theme.font(.body)))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: need, initial: true) { window.centerMin["plugins"] = need }
        .task { plugins.update { $0.open() } }
    }

    private func toolbar(_ view: PluginsView) -> some View {
        let theme = settings.theme
        let title = view.filter == .all ? L("ui-plugins-all") : view.filter.title
        return HStack(spacing: theme.spacing(1)) {
            Text(title).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis)).lineLimit(1)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("plugins-title")
            Spacer(minLength: 0)
            PluginFileButton()
            if view.catalog {
                IconButton(symbol: .arrowClockwise, label: L("ui-update-check"), animateIcon: true,
                           action: { plugins.update { $0.check() } }, identifier: "plugins-check")
                    .opacity(view.checking ? 0 : 1)
                    .overlay { if view.checking { Spinner() } }
                    .disabled(view.checking)
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
    }
}

private struct PluginFileButton: View {
    @Environment(PluginsStore.self) private var plugins
    @Environment(\.filePicker) private var picker

    var body: some View {
        Button { Task { await plugins.pickFile(picker) } } label: { Label(L("plugin-list-from-file") + "…", icon: .folderPlus) }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
            .fixedSize()
            .accessibilityIdentifier("plugins-from-file")
    }
}

struct PluginsCatalogNote: View {
    @Environment(PluginsStore.self) private var plugins
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let view = plugins.snapshot
        if let issue = view.issue {
            PanelBanner(title: issue.message, detail: issue.detail, symbol: .warning, alert: true, buttons: [
                BannerButton(title: L("ui-retry"), enabled: !view.checking, identifier: "plugins-retry") { plugins.update { $0.check() } },
            ])
        } else if let checked = view.checked {
            Text(checked).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).numeric()
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(theme.spacing(2))
                .accessibilityIdentifier("plugins-checked")
        }
    }
}

extension PluginFilter {
    @MainActor var title: String {
        switch self {
        case .all: L("ui-manage-all")
        case .installed: L("plugin-list-installed")
        case .updates: L("plugin-list-update")
        case .hosts: L("plugin-home-host")
        case .local: L("plugin-home-local")
        }
    }
}

extension PluginCommand {
    var icon: Icon {
        switch self {
        case .install: .plus
        case .files: .fileText
        case .uninstall, .forceRemove: .trash
        case .cancel: .x
        case .update, .retry, .reinstall, .refresh: .arrowClockwise
        }
    }
}

extension Image {
    @MainActor init(plugin svg: String?) {
        self = Image(nsImage: PluginIcons.image(svg) ?? .icon(.puzzle)).renderingMode(.template)
    }
}

struct PluginMenu: View {
    let buttons: [PluginButton]
    let run: @MainActor (PluginCommand) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if !buttons.isEmpty {
            RokanMenu(title: L("plugin-view-more")) {
                for button in buttons {
                    MenuEntry(title: button.title, icon: button.command.icon, enabled: button.blocked == nil, danger: button.danger,
                              identifier: "plugin-menu-\(button.command)", hint: button.blocked) { run(button.command) }
                }
            } label: {
                Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.icon))
                    .frame(width: CGFloat(settings.theme.metrics.h32), height: CGFloat(settings.theme.metrics.h32))
            }
            .fixedSize()
            .accessibilityIdentifier("plugin-more")
            .accessibilityLabel(L("plugin-view-more"))
            .rokanTooltip(L("plugin-view-more"))
        }
    }
}

struct PluginCommandButton: View {
    let button: PluginButton
    let identifier: String
    let run: @MainActor () -> Void

    var body: some View {
        Button(action: run) { Text(verbatim: button.title) }
            .buttonStyle(RokanButtonStyle(kind: button.danger ? .danger : .secondary, size: .compact))
            .disabled(button.blocked != nil)
            .rokanTooltip(button.blocked ?? "")
            .accessibilityIdentifier(identifier)
    }
}
