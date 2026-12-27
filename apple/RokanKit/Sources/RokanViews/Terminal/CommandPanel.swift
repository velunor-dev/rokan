// The commands of a plugin stand in a group of their own. They can only be filled in, never run from here.
import RokanCore
import RokanKit
import SwiftUI

struct QuickGroups<Row: View>: View {
    let groups: [QuickGroup]
    var move: ((String, String) -> Void)?
    @ViewBuilder let row: (QuickCommand, QuickGroup) -> Row
    @Environment(SettingsStore.self) private var settings
    @State private var collapsed: Set<String> = []

    var body: some View {
        let theme = settings.theme
        ForEach(groups, id: \.name) { group in
            let closed = collapsed.contains(group.name)
            Button {
                if closed { collapsed.remove(group.name) } else { collapsed.insert(group.name) }
            } label: {
                HStack(spacing: theme.spacing(2)) {
                    DisclosureCaret(open: !closed, size: CGFloat(theme.metrics.iconSmall))
                    Text(group.title).lineLimit(1).rokanTooltip(group.title, when: .truncated)
                    Text(String(group.items.count)).numeric()
                    if group.plugin {
                        Spacer(minLength: 0)
                        Text(L("ui-plugins-from")).fixedSize()
                    }
                }
                .groupLabel(theme)
                .padding(.horizontal, theme.spacing(2))
                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h28), alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityHint(L(closed ? "ui-group-expand" : "ui-group-collapse"))
            Expansion(open: !closed, rows: group.items.count, alignment: .leading, lazy: true) {
                if let move {
                    DragRows(items: group.items, id: \.id, move: { from, to in
                        move(group.items[from].id, group.items[to].id)
                    }) { index, item in row(item, group).modifier(ExpansionRow(index: index)) }
                } else {
                    ForEach(group.items.indexed, id: \.element.id) { index, item in
                        row(item, group).modifier(ExpansionRow(index: index))
                    }
                }
            }
        }
    }
}

struct CommandPanel: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app
    @Environment(SessionsStore.self) private var store
    @Environment(CommandsStore.self) private var commands
    @State private var query = ""
    @State private var hovering: String?
    @FocusState private var focused: String?
    @State private var error: String?
    private var theme: Theme { settings.theme }

    var body: some View {
        let groups = settings.quickGroups(matching: query)
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                CommandField(text: query, placeholder: L("ui-quick-filter"), identifier: "quick-filter", icon: .magnifyingGlass, small: true) {
                    query = $0
                } command: { _ in false }
                IconButton(icon: .plus, labelID: "ui-quick-create", identifier: "quick-add") {
                    window.openQuickCommands(app: app, adding: true)
                }
                RokanMenu {
                    MenuEntry(title: L("ui-quick-manage"), icon: .gear) { window.openQuickCommands(app: app) }
                } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall)).frame(width: CGFloat(theme.metrics.h24)) }
                .accessibilityLabel(L("ui-more"))
            }
            .padding(.horizontal, theme.spacing(2))
            if let error = settings.quickCommandsError ?? error { ErrorText(text: error).padding(.horizontal, theme.spacing(2)) }
            if settings.quickGroups.isEmpty {
                VStack(spacing: theme.spacing(2)) {
                    Text(L("ui-quick-empty"))
                    Text(L("ui-quick-empty-note")).foregroundStyle(theme.color(.textSecondary)).multilineTextAlignment(.center)
                    Button { window.openQuickCommands(app: app, adding: true) } label: {
                        Label(L("ui-quick-create"), icon: .plus)
                    }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                }
                .padding(theme.spacing(3))
                .frame(maxWidth: .infinity)
            } else {
                target.padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h24))
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        if groups.isEmpty { Text(L("ui-quick-no-results")).padding(theme.spacing(2)) }
                        QuickGroups(groups: groups) { row($0, runs: !$1.plugin) }
                    }
                    .overlayScrollers()
                }
            }
        }
        .font(Font(theme.font(.body)))
        .padding(.vertical, theme.spacing(1))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    @ViewBuilder private var target: some View {
        if store.snapshot.syncInput {
            Label(labelCount(id: "ui-sync-active", n: CommandBar.receiving(store.snapshot)), icon: .arrowLineRight)
                .foregroundStyle(theme.color(.statusWarn))
        } else {
            Text(store.focusedSession.map { L("ui-quick-target", ["name": $0.name]) } ?? L("ui-monitor-none"))
                .lineLimit(1).truncationMode(.middle).foregroundStyle(theme.color(.textSecondary))
        }
    }

    private func row(_ item: QuickCommand, runs: Bool) -> some View {
        let over = hovering == item.id || focused == item.id || focused == "fill-\(item.id)" || focused == "execute-\(item.id)"
        return HStack(spacing: over ? theme.spacing(1) : 0) {
            Button { perform(item, item.click) } label: {
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: theme.spacing(1)) {
                        Text(item.name).fontWeight(.medium)
                        if item.click == .execute { Mark(text: L("ui-quick-direct")) }
                    }
                    Text(verbatim: item.command).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textSecondary))
                }
                .lineLimit(1).truncationMode(.middle)
                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h44), alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .focusable(interactions: .activate)
            .focused($focused, equals: item.id)
            .accessibilityIdentifier("quick-row-\(item.id)")
            .rokanTooltip("\(item.name)\n\(item.command)", when: .truncated)
            HStack(spacing: theme.spacing(1)) {
                Button(L("ui-quick-fill")) { perform(item, .fill) }
                    .focused($focused, equals: "fill-\(item.id)")
                if runs {
                    Button { perform(item, .execute) } label: { Label(L("ui-batch-execute"), icon: .play) }
                        .focused($focused, equals: "execute-\(item.id)")
                }
            }
            .fixedSize()
            .rowActions(over)
            .frame(width: over ? nil : 0, alignment: .trailing)
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        .padding(.horizontal, theme.spacing(2))
        .background(over ? theme.color(.selectionRow) : Color.clear)
        .onHover { hovering = $0 ? item.id : nil }
        .rokanContextMenu(item.name) {
            MenuEntry(title: L("ui-quick-fill"), icon: .cursorText) { perform(item, .fill) }
            if runs { MenuEntry(title: L("ui-batch-execute"), icon: .play) { perform(item, .execute) } }
        }
        .accessibilityActions {
            Button(L("ui-quick-fill")) { perform(item, .fill) }
            if runs { Button(L("ui-batch-execute")) { perform(item, .execute) } }
        }
    }

    private func perform(_ item: QuickCommand, _ click: QuickClick) {
        error = window.applyQuickCommand(item.command, click: click, store: store, commands: commands, settings: settings)
    }
}

extension WindowState {
    func applyQuickCommand(_ line: String, click: QuickClick, store: SessionsStore, commands: CommandsStore, settings: SettingsStore) -> String? {
        let session = store.focusedSession
        let delivery = commands.commands.send(session: session?.id, line: line, click: click)
        if delivery.toBar {
            commandBar.fill(line)
            Task { await focusCommandBar(settings: settings) }
        } else if delivery.sent, !store.snapshot.syncInput || session?.receiving == true {
            focusTerminal(session)
        }
        return delivery.message
    }
}
