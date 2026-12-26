// The full row and More share actions. Without the room for all, the actions go into More first and the views only when that
// is not enough. Measure the rows without rebuilding the table during a resize.
import RokanCore
import RokanKit
import SwiftUI

struct OverviewToolbar: View {
    enum Item: Hashable {
        case new, `import`, refresh
    }

    static let emptyItems: [Item] = [.new, .import]

    let actions: HostActions
    var body: some View {
        ViewThatFits(in: .horizontal) {
            Row(actions: actions, folded: .nothing)
            Row(actions: actions, folded: .actions)
            Row(actions: actions, folded: .all)
        }
    }

    enum Fold {
        case nothing, actions, all
    }

    struct Row: View {
        let actions: HostActions
        let folded: Fold
        @Environment(SettingsStore.self) private var settings

        var body: some View {
            let mode = settings.overviewMode
            let views: [(mode: OverviewMode, label: String, id: String)] = [
                (.list, "ui-hosts-list", "overview-list"), (.matrix, "ui-hosts-matrix", "overview-matrix"),
                (.topology, "ui-hosts-topology", "overview-topology"),
            ]
            HStack(spacing: settings.theme.spacing(1)) {
                if folded != .all {
                    SegControl(labelID: "ui-menu-view", choices: views.map { Choice(value: $0.mode, title: L($0.label), identifier: $0.id) },
                               selected: mode, pick: settings.setOverviewMode)
                }
                Button { actions.window.batch.active = true } label: {
                    Label(L("ui-batch"), icon: .lightning)
                }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                .accessibilityIdentifier("overview-batch")
                if folded != .nothing {
                    ToolbarButton(item: .new, actions: actions)
                    let items: [Item] = [.import, .refresh]
                    Dropdown(
                        titleID: "ui-more", identifier: "overview-more",
                        choices: (folded == .all ? views : []).map { Choice(value: $0.id, title: L($0.label), identifier: $0.id) } + items.map {
                            let identifier = ToolbarButton.identifier($0)
                            return Choice(value: identifier, title: L(ToolbarButton.label($0)), identifier: identifier, actionIcon: ToolbarButton.icon($0))
                        },
                        selected: folded == .all ? views.first { $0.mode == mode }?.id ?? "" : "", displayTitle: L("ui-more")
                    ) { value in
                        if let item = items.first(where: { ToolbarButton.identifier($0) == value }) {
                            ToolbarButton.run(item, actions: actions)
                        } else if let view = views.first(where: { $0.id == value }) {
                            settings.setOverviewMode(view.mode)
                        }
                    }
                    .fixedSize()
                } else {
                    ForEach([Item.import, .new, .refresh], id: \.self) { item in
                        ToolbarButton(item: item, actions: actions)
                    }
                }
            }
            .fixedSize()
        }    }
}

struct ToolbarButton: View {
    let item: OverviewToolbar.Item
    let actions: HostActions
    @Environment(SettingsStore.self) private var settings

    static func label(_ item: OverviewToolbar.Item) -> String {
        switch item {
        case .new: "ui-host-new"
        case .import: "ui-host-import"
        case .refresh: "ui-hosts-refresh"
        }
    }

    static func icon(_ item: OverviewToolbar.Item) -> Icon {
        switch item {
        case .new: .plus
        case .import: .downloadSimple
        case .refresh: .arrowClockwise
        }
    }

    static func identifier(_ item: OverviewToolbar.Item) -> String {
        switch item {
        case .new: "overview-new"
        case .import: "overview-import"
        case .refresh: "overview-refresh"
        }
    }

    static func run(_ item: OverviewToolbar.Item, actions: HostActions) {
        switch item {
        case .new: Task { await actions.newConnection() }
        case .import: actions.importHosts()
        case .refresh: Task { await actions.refresh() }
        }
    }

    private func titled(_ icon: Icon?) -> some View {
        let theme = settings.theme
        return Button { Self.run(item, actions: actions) } label: {
            HStack(spacing: theme.spacing(1)) {
                if let icon { Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true) }
                Text(L(item == .import && actions.hosts.snapshot.total == 0 ? "ui-empty-hosts-import" : Self.label(item)))
            }
            .lineLimit(1)
        }
        .fixedSize()
        .accessibilityIdentifier(Self.identifier(item))
    }

    var body: some View {
        switch item {
        case .new, .import:
            titled(item == .new ? Self.icon(item) : nil).buttonStyle(RokanButtonStyle(kind: .secondary))
        case .refresh:
            IconButton(
                symbol: Self.icon(item),
                label: L(Self.label(item)), animateIcon: item == .refresh, action: { Self.run(item, actions: actions) },
                identifier: Self.identifier(item)
            )
        }
    }
}
