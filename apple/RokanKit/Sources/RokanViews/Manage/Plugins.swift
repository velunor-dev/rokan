import RokanCore
import RokanKit
import SwiftUI

struct PluginActivity: Equatable {
    let host: String
    let pane: PluginsPane

    var tabs: [String] { pane.rows.compactMap { $0.tab ? $0.id : nil } }

    func announcement(after old: Self) -> String? {
        guard host == old.host, let previous = old.pane.task, previous.tone == .running, let run = previous.run else { return nil }
        if let task = pane.task {
            return task.run == run && task.id == previous.id && task.tone != .running ? task.title : nil
        }
        guard pane.view == .list, pane.notice != old.pane.notice, old.tabs.contains(previous.id), !tabs.contains(previous.id) else { return nil }
        return pane.notice
    }
}

struct PluginsPage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @FocusState private var focusedTab: String?
    @Environment(\.filePicker) private var picker
    private var theme: Theme { settings.theme }

    var body: some View {
        let plugins = store.plugins
        let pane = plugins.pane
        let row = pane.rows.first { $0.id == pane.selected }
        let menu = pane.selected == nil ? [pane.installFile] : row?.menu ?? []
        ManageToolbar {
            PanelTabs(choices: tabs(plugins), selected: pane.selected ?? "", moreLabel: L("plugin-view-tab-more"), selectionFocus: $focusedTab) { id in
                store.selectPlugin(id.isEmpty ? nil : id)
            }
            .padding(.leading, theme.spacing(3))
            .onChange(of: PluginActivity(host: store.snapshot.connection, pane: pane)) { old, next in
                let title = next.announcement(after: old)
                let tabs = next.tabs
                if title != nil || old.pane.selected != next.pane.selected || old.tabs.contains(where: { !tabs.contains($0) }) {
                    focusedTab = pane.selected ?? ""
                }
                if let title { AccessibilityNotification.Announcement(title).post() }
            }
        } actions: {
            if !menu.isEmpty {
                RokanMenu(title: L("plugin-view-more")) {
                    for button in menu {
                        MenuEntry(title: button.title, icon: icon(button.command), enabled: button.blocked == nil,
                                  danger: button.danger, identifier: "plugin-menu-\(button.command)", hint: button.blocked) {
                            if let row { store.runPlugin(row.id, button.command) }
                            else { Task { await store.pickPluginFile(picker) } }
                        }
                    }
                } label: {
                    Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon))
                        .frame(width: CGFloat(theme.metrics.h32), height: CGFloat(theme.metrics.h32))
                }
                .accessibilityIdentifier("plugin-more")
                .accessibilityLabel(L("plugin-view-more"))
                .rokanTooltip(L("plugin-view-more"))
            }
        }
        let headline = row?.headline ?? pane.headline
        PanelHeader(trailing: theme.spacing(2)) {
            Text(verbatim: headline).rokanTooltip(headline, when: .truncated)
            if pane.loading { Spinner() }
            Spacer(minLength: 0)
            if pane.view == .page, let stamp = plugins.page?.readAt {
                Text(L("plugin-view-read-at", ["time": dayTime(seconds: Int64(stamp), withSeconds: false)])).numeric()
            }
            if let row, let update = row.update {
                if let text = row.updateText { Text(verbatim: text).rokanTooltip(text, when: .truncated) }
                PluginCommandButton(row: row, button: update)
            }
        }
        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        if let issue = pane.issue {
            PanelBanner(title: issue.message, detail: issue.detail, alert: true)
        }
        if let notice = pane.notice {
            PanelBanner(title: notice, dismiss: store.dismissPluginNotice)
        }
        if let task = pane.task {
            PluginTaskBanner(task: task, page: pane.view == .page)
        }
        GuardFeedback(detail: pane.portNote)
        switch pane.view {
        case .list: PluginList(rows: pane.rows, notes: pane.notes)
        case .notice(let title, let detail, let raw, let button):
            ContentUnavailableView {
                theme.emptyStateLabel(title, icon: .warning)
            } description: {
                Text(verbatim: detail)
                if let raw {
                    Text(verbatim: raw).font(Font(theme.font(.mono))).textSelection(.enabled)
                        .padding(theme.spacing(2)).background(theme.color(.field))
                }
            } actions: {
                if let row, let button { PluginCommandButton(row: row, button: button) }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .page, .task:
            if let task = pane.task, pane.view == .task || plugins.showsOutput {
                PluginTaskOutput(task: task)
            } else if pane.view == .page, let page = plugins.page {
                PluginPageView(page: page).id(page.id)
            }
        }
    }

    private func tabs(_ plugins: PluginsState) -> [Choice<String>] {
        var result = [Choice(value: "", title: L("plugin-view-list"), identifier: "plugin-tab-list")]
        for row in plugins.pane.rows where row.tab {
            result.append(Choice(value: row.id, title: row.name, identifier: "plugin-tab-\(row.id)", spoken: row.statusText,
                                 leadingIcon: .puzzle, leadingImage: plugins.icon(row), mark: row.busy ? .busy : row.dot == .alert ? .alert : nil))
        }
        return result
    }

    private func icon(_ command: PluginCommand) -> Icon {
        switch command {
        case .install: .folderPlus
        case .files: .fileText
        case .uninstall, .forceRemove: .trash
        case .cancel: .x
        case .update, .retry, .reinstall, .refresh: .arrowClockwise
        }
    }
}

private struct PluginCommandButton: View {
    let row: PluginRow
    let button: PluginButton
    @Environment(ManageStore.self) private var store

    var body: some View {
        Button { store.runPlugin(row.id, button.command) } label: { Text(verbatim: button.title) }
            .buttonStyle(RokanButtonStyle(kind: button.danger ? .danger : .secondary, size: .compact))
            .disabled(button.blocked != nil)
            .rokanTooltip(button.blocked ?? "")
            .accessibilityIdentifier("plugin-button-\(row.id)")
    }
}

extension PluginRow {
    var listDot: DotState? { busy ? nil : DotState(dot) }
}

struct PluginList: View {
    enum Focus: Hashable {
        case row(String), button(String)

        var id: String {
            switch self {
            case .row(let id), .button(let id): id
            }
        }
    }

    let rows: [PluginRow]
    let notes: [String]
    @Environment(SettingsStore.self) private var settings
    @Environment(ManageStore.self) private var store
    @FocusState private var focused: Focus?
    private var theme: Theme { settings.theme }

    var body: some View {
        GeometryReader { geometry in
            let widths = pluginColumns(table: .list, kinds: [], width: Float(geometry.size.width), scale: theme.metrics.scale).map { CGFloat($0) }
            VStack(spacing: 0) {
                PanelTableRow(header: true) {
                    Text(L("plugin-view-name")).frame(width: widths[0], alignment: .leading)
                    if widths[1] > 0 { Text(L("plugin-view-summary")).frame(width: widths[1], alignment: .leading) }
                    Text(L("plugin-view-source")).frame(width: widths[2], alignment: .leading)
                    Text(L("plugin-view-version")).frame(width: widths[3], alignment: .leading)
                    Text(L("plugin-view-status"))
                }
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            ForEach(rows, id: \.id) { row in
                                item(row, widths).id(row.id)
                            }
                            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                                ForEach(notes.indices, id: \.self) { Text(verbatim: notes[$0]) }
                            }
                            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            .padding(theme.spacing(2))
                        }
                        .overlayScrollers()
                    }
                    .onMoveCommand { direction in
                        if let next = rows.map(\.id).neighbour(of: focused?.id ?? "", moving: direction, vertical: true) {
                            proxy.scrollTo(next)
                            focused = .row(next)
                        }
                    }
                }
            }
        }
    }

    private func item(_ row: PluginRow, _ widths: [CGFloat]) -> some View {
        let quiet = theme.color(.textTertiary)
        let dim = row.status == .unsupported
        let cells = HStack(spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                Image(nsImage: store.plugins.icon(row) ?? .icon(.puzzle)).renderingMode(.template)
                    .glyph(CGFloat(theme.metrics.icon)).foregroundStyle(quiet)
                Text(verbatim: row.name).truncationMode(.middle).rokanTooltip(row.name, when: .truncated)
            }
            .frame(width: widths[0], alignment: .leading)
            if widths[1] > 0 {
                Text(verbatim: row.summary).foregroundStyle(quiet).rokanTooltip(row.summary, when: .truncated)
                    .frame(width: widths[1], alignment: .leading)
            }
            Text(verbatim: row.source).foregroundStyle(quiet).rokanTooltip(row.source, when: .truncated)
                .frame(width: widths[2], alignment: .leading)
            Text(verbatim: row.version ?? "—").font(Font(theme.font(.mono)))
                .foregroundStyle(dim || row.version == nil ? quiet : theme.color(.text))
                .rokanTooltip(row.version ?? "", when: .truncated).frame(width: widths[3], alignment: .leading)
            HStack(spacing: theme.spacing(1)) {
                if let dot = row.listDot { StatusDot(state: dot) }
                else { Spinner() }
                Text(verbatim: row.statusText)
                    .foregroundStyle(row.dot == .alert ? theme.color(.textAlert) : dim || row.status == .notInstalled ? quiet : theme.color(.text))
                    .rokanTooltip(row.statusText, when: .truncated).layoutPriority(1)
                if let note = row.note {
                    Text(verbatim: note).foregroundStyle(quiet).rokanTooltip(note, when: .truncated)
                }
            }
            .frame(width: widths[4], alignment: .leading)
        }
        .foregroundStyle(dim ? quiet : theme.color(.text))
        .contentShape(Rectangle())
        let label = Text(verbatim: [row.name, row.statusText, row.note].compactMap { $0 }.joined(separator: ", "))
        return PanelTableRow {
            Group {
                if row.tab {
                    Button { store.selectPlugin(row.id) } label: { cells }
                        .buttonStyle(.plain)
                        .onKeyPress(.return) {
                            store.selectPlugin(row.id)
                            return .handled
                        }
                } else {
                    cells.accessibilityElement(children: .ignore).focusable()
                }
            }
            .focused($focused, equals: .row(row.id))
            .accessibilityLabel(label)
            .accessibilityIdentifier("plugin-row-\(row.id)")
            HStack(spacing: theme.spacing(0)) {
                if let button = row.button {
                    PluginCommandButton(row: row, button: button).focused($focused, equals: .button(row.id))
                }
                if row.tab {
                    Button { store.selectPlugin(row.id) } label: {
                        Image(icon: .caretRight).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(quiet)
                            .frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
                    }
                    .buttonStyle(.plain).focusable(false).accessibilityHidden(true)
                }
            }
            .frame(width: widths[5], alignment: .trailing)
        }
    }
}
