// List positions must be available before SwiftUI asks for a row. Keep the outer slot by
// block and index, and bind the visible controls to the key returned with the lazy page.
// LazyVStack retains offscreen rows after scrolling. Only appeared rows subscribe to new table pages.
import RokanCore
import RokanKit
import SwiftUI

struct PluginPageView: View {
    let page: PluginPage
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var items: [Item] = []
    private var theme: Theme { settings.theme }

    private struct Layout: Equatable {
        let page: PluginPage
        let width: CGFloat
        let scale: Float
    }

    private struct Item: Identifiable {
        struct ID: Hashable {
            let block: Int
            let position: Int
        }

        let id: ID
        let part: Part
    }

    private enum Part {
        case heading(String, [PluginAct], Bool, Bool)
        case note(String, Bool)
        case failure(PluginText)
        case facts([PluginFact])
        case service(PluginServiceRow?, [CGFloat])
        case port(PluginPortRow?, [CGFloat])
        case log(PluginLogRow)
        case table(String, UInt64, [PluginColumn], [CGFloat], [PluginAct], Int?)
    }

    var body: some View {
        GeometryReader { geometry in
            let layout = Layout(page: page, width: geometry.size.width, scale: theme.metrics.scale)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(items) { item in
                        VStack(alignment: .leading, spacing: 0) { content(item.part) }
                    }
                }
                .overlayScrollers(fade: .background)
            }
            .onChange(of: layout, initial: true) { items = makeItems(layout) }
        }
    }

    private func makeItems(_ layout: Layout) -> [Item] {
        var result: [Item] = []
        func widths(_ table: PluginTable, _ kinds: [PluginColumnKind] = []) -> [CGFloat] {
            pluginColumns(table: table, kinds: kinds, width: Float(layout.width), scale: layout.scale).map { CGFloat($0) }
        }
        for (block, value) in layout.page.blocks.enumerated() {
            func append(_ part: Part, _ position: Int = 0) {
                result.append(Item(id: Item.ID(block: block, position: position), part: part))
            }
            func begin(_ title: String, _ actions: [PluginAct], _ load: PluginLoad, table: Bool) -> Bool {
                append(.heading(title, actions, load.loading && load.loaded, table))
                if let issue = load.failure { append(.failure(issue), -1) }
                if load.loading && !load.loaded { append(.note(L("plugin-view-reading"), true), -2) }
                return load.loaded
            }
            switch value {
            case .actions(let actions):
                append(.heading("", actions, false, false))
            case .services(let rows, let issue):
                append(.heading(L("plugin-view-services"), [], false, false))
                if let issue { append(.failure(issue), -1) }
                let sizes = widths(.services)
                append(.service(nil, sizes), -2)
                for (i, row) in rows.enumerated() { append(.service(row, sizes), i + 1) }
            case .ports(let rows, let current):
                append(.heading(L("plugin-view-ports"), [], false, false))
                let sizes = widths(.ports(current: current))
                append(.port(nil, sizes), -2)
                for (i, row) in rows.enumerated() { append(.port(row, sizes), i + 1) }
            case .logs(let rows, let issue):
                append(.heading(L("plugin-view-logs"), [], false, false))
                if let issue { append(.failure(issue), -1) }
                for (i, row) in rows.enumerated() { append(.log(row), i + 1) }
            case .status(_, let title, let load, let values, let actions):
                if begin(title, actions, load, table: false) {
                    append(values.isEmpty ? .note(L("plugin-view-empty"), false) : .facts(values), 1)
                    if let cut = load.truncated { append(.note(cut, false), -3) }
                }
            case .table(let query, let title, let load, let columns, let count, let version, let actions, let rowActions):
                if begin(title, actions, load, table: true) {
                    let sizes = widths(.data(rowActions: !rowActions.isEmpty), columns.map(\.kind))
                    append(.table(query, version, columns, sizes, rowActions, nil), -4)
                    if count == 0 { append(.note(L("plugin-view-empty"), false), -2) }
                    for i in 0..<Int(count) { append(.table(query, version, columns, sizes, rowActions, i), i + 1) }
                    if let cut = load.truncated { append(.note(cut, false), -3) }
                }
            }
        }
        return result
    }

    @ViewBuilder private func content(_ part: Part) -> some View {
        switch part {
        case .heading(let title, let actions, let loading, let table):
            HStack(spacing: theme.spacing(1)) {
                if !title.isEmpty {
                    Text(verbatim: title).groupLabel(theme)
                        .accessibilityAddTraits(.isHeader).accessibilityIdentifier("plugin-block-\(title)")
                }
                if loading { Spinner() }
                Spacer(minLength: 0)
                ForEach(actions, id: \.id) { action in
                    Button { store.requestPluginAction(action.id) } label: {
                        HStack(spacing: theme.spacing(0)) {
                            if action.busy { Spinner() }
                            else if table { Image(icon: .plus).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true) }
                            Text(verbatim: action.title)
                        }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .disabled(action.blocked != nil || action.busy)
                    .rokanTooltip(action.blocked ?? "")
                    .accessibilityIdentifier("plugin-action-\(action.id)")
                }
            }
            .frame(minHeight: CGFloat(theme.metrics.h24))
            .padding(.horizontal, theme.spacing(2)).padding(.top, theme.spacing(3)).padding(.bottom, theme.spacing(0))
        case .note(let text, let busy):
            HStack(spacing: theme.spacing(1)) {
                if busy { Spinner() }
                Text(verbatim: text).foregroundStyle(theme.color(.textTertiary))
            }
            .padding(.horizontal, theme.spacing(2)).frame(minHeight: CGFloat(theme.metrics.h32))
        case .failure(let issue):
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(L("plugin-view-unreadable"))
                Text(verbatim: issue.message)
                if let raw = issue.detail { Text(verbatim: raw).font(Font(theme.font(.mono))) }
            }
            .textSelection(.enabled).padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(1))
        case .facts(let values):
            let column = GridItem(.adaptive(minimum: 7 * theme.spacing(6)), spacing: theme.spacing(5), alignment: .topLeading)
            LazyVGrid(columns: [column], alignment: .leading, spacing: theme.spacing(1)) {
                ForEach(values, id: \.id) { fact in
                    VStack(alignment: .leading, spacing: theme.spacing(0)) {
                        Text(verbatim: fact.label).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        Text(verbatim: fact.value.text).font(Font(theme.font(fact.kind == .text || fact.kind == .id ? .mono : .body)))
                            .foregroundStyle(theme.color(fact.value.quiet ? .textTertiary : .text)).textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(1))
        case .service(let row, let widths): service(row, widths)
        case .port(let row, let widths): port(row, widths)
        case .log(let row):
            PanelTableRow {
                Text(verbatim: row.title).font(Font(theme.font(.mono))).truncationMode(.middle).rokanTooltip(row.title, when: .truncated)
                Spacer(minLength: 0)
                Button { store.showPluginLog(row.index) } label: { Label(L("plugin-view-in-logs"), icon: .arrowRight) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                    .disabled(row.blocked != nil).rokanTooltip(row.blocked ?? "").accessibilityHint(row.blocked ?? "")
                    .accessibilityIdentifier("plugin-log-\(row.index)")
            }
        case .table(let query, let version, let columns, let widths, let actions, let index):
            if let index {
                PluginDataRow(query: query, version: version, index: index, columns: columns, widths: widths, actions: actions)
            } else {
                PanelTableRow(header: true) {
                    ForEach(columns.indices, id: \.self) { i in
                        Text(verbatim: columns[i].label).rokanTooltip(columns[i].label, when: .truncated)
                            .frame(width: widths[i], alignment: columns[i].alignment)
                    }
                }
            }
        }
    }

    private func cell(_ text: String, _ width: CGFloat, mono: Bool = false) -> some View {
        Text(verbatim: text).font(mono ? Font(theme.font(.mono)) : nil).truncationMode(mono ? .middle : .tail)
            .rokanTooltip(text, when: .truncated).frame(width: width, alignment: .leading)
    }

    private func service(_ row: PluginServiceRow?, _ widths: [CGFloat]) -> some View {
        PanelTableRow(header: row == nil) {
            cell(row?.unit ?? L("plugin-view-unit"), widths[0], mono: row != nil)
            if let row {
                HStack(spacing: theme.spacing(1)) {
                    StatusDot(state: DotState(row.dot))
                    Text(verbatim: row.state).rokanTooltip(row.state, when: .truncated)
                    if let note = row.stateNote {
                        Text(verbatim: note).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(note, when: .truncated)
                    }
                }
                .frame(width: widths[1], alignment: .leading)
                Text(verbatim: row.description).foregroundStyle(theme.color(.textTertiary))
                    .rokanTooltip(row.description, when: .truncated).frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: theme.spacing(0)) {
                    ForEach(row.commands, id: \.self) { command in
                        let title = switch command {
                        case .start: L("plugin-view-start")
                        case .restart: L("plugin-view-restart")
                        case .stop: L("plugin-view-stop")
                        default: command.title
                        }
                        Button { store.pluginService(row.unit, command) } label: {
                            if command == .start { Label(title, icon: .play) } else { Text(verbatim: title) }
                        }
                        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                        .disabled(store.refused(.service(scope: .system, unit: row.unit, action: command)))
                        .accessibilityIdentifier("plugin-service-\(row.unit)-\(command)")
                    }
                }
                .frame(minWidth: widths[3], alignment: .trailing).layoutPriority(1)
            } else {
                cell(L("plugin-view-status"), widths[1])
                cell(L("plugin-view-description"), widths[2])
            }
        }
    }

    private func port(_ row: PluginPortRow?, _ widths: [CGFloat]) -> some View {
        PanelTableRow(header: row == nil) {
            cell(row?.port ?? L("ui-editor-port"), widths[0], mono: row != nil)
            cell(row?.label ?? L("plugin-view-use"), widths[1])
            if widths[2] > 0 { cell(row == nil ? L("plugin-view-current") : row?.current ?? "—", widths[2], mono: row != nil) }
            if let row {
                Text(verbatim: row.state).rokanTooltip(row.state, when: .truncated)
                    .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: theme.spacing(0)) {
                    if row.busy { Spinner() }
                    if let action = row.open {
                        Button { store.openPluginPort(row.index) } label: { Text(verbatim: action.title) }
                            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                            .disabled(row.busy || action.blocked != nil || store.refused(.firewall)).rokanTooltip(action.blocked ?? "")
                            .accessibilityIdentifier("plugin-open-port-\(row.index)")
                    }
                    if row.inFirewall {
                        Button { store.section = .firewall } label: { Label(L("plugin-view-in-firewall"), icon: .arrowRight) }
                            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                            .accessibilityIdentifier("plugin-firewall-\(row.index)")
                    }
                }
                .frame(minWidth: widths[4], alignment: .trailing).layoutPriority(1)
            } else {
                cell(L("plugin-view-firewall"), widths[3])
            }
        }
    }
}

private extension PluginColumn {
    var alignment: Alignment { kind == .number || kind == .bytes ? .trailing : .leading }
}

struct PluginDataRow: View {
    let query: String
    let version: UInt64
    let index: Int
    let columns: [PluginColumn]
    let widths: [CGFloat]
    let actions: [PluginAct]
    @State private var visible = false
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State var hovering = false
    @FocusState private var focused: String?
    private var theme: Theme { settings.theme }

    var body: some View {
        VStack(spacing: 0) {
            if visible, let rows = store.plugins.rows(query), rows.version == version, let row = rows.row(at: index) {
                cells(row).id(row.key)
            }
        }
        .frame(minHeight: CGFloat(theme.metrics.h32))
        .onAppear { visible = true }
        .onDisappear { visible = false }
    }

    private func cells(_ row: PluginTableRow) -> some View {
        let name = row.key ?? ""
        let label = zip(columns, row.cells).flatMap { [$0.label, $1.text] } + [row.note].compactMap { $0 }
        return PanelTableRow {
            HStack(spacing: theme.spacing(1)) {
                ForEach(columns.indices, id: \.self) { i in
                    let cell = row.cells[i]
                    Text(verbatim: cell.text)
                        .font(Font(theme.font(i == 0 || columns[i].kind == .id ? .mono : .body)))
                        .foregroundStyle(theme.color(cell.quiet ? .textTertiary : .text))
                        .truncationMode(i == 0 ? .middle : .tail).rokanTooltip(cell.text, when: .truncated)
                        .frame(width: widths[i], alignment: columns[i].alignment)
                }
            }
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(Text(verbatim: label.joined(separator: ", ")))
            .accessibilityIdentifier("plugin-data-\(query)-\(index)")
            .accessibilityActions {
                if let key = row.key {
                    ForEach(actions, id: \.id) { action in
                        if action.blocked == nil && !action.busy {
                            Button("\(action.title) \(key)") { store.requestPluginAction(action.id, row: key) }
                        }
                    }
                }
            }
            if !actions.isEmpty {
                HStack(spacing: theme.spacing(0)) {
                    if let key = row.key {
                        if actions.count >= 3 {
                            RokanMenu(title: name) {
                                for action in actions {
                                    MenuEntry(title: action.title, icon: action.danger ? .trash : .pencilSimple, enabled: action.blocked == nil && !action.busy,
                                              danger: action.danger, hint: action.blocked) { store.requestPluginAction(action.id, row: key) }
                                }
                            } label: {
                                if actions.contains(where: \.busy) { Spinner() }
                                else { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)) }
                            }
                            .accessibilityLabel(Text(verbatim: L("plugin-view-more") + " " + key))
                            .accessibilityIdentifier("plugin-more-\(query)-\(index)")
                            .focused($focused, equals: "more")
                        } else {
                            ForEach(actions, id: \.id) { action in
                                Button { store.requestPluginAction(action.id, row: key) } label: {
                                    HStack(spacing: theme.spacing(0)) {
                                        if action.busy { Spinner() }
                                        Text(verbatim: action.title).foregroundStyle(theme.color(action.danger ? .textAlert : .text))
                                    }
                                }
                                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                                .disabled(action.blocked != nil || action.busy).rokanTooltip(action.blocked ?? "")
                                .focused($focused, equals: action.id)
                                .accessibilityLabel(Text(verbatim: action.title + " " + key))
                                .accessibilityHidden(true)
                            }
                        }
                    } else if let note = row.note {
                        Text(verbatim: note).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(note, when: .truncated).accessibilityHidden(true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
                .rowActions(row.key == nil || hovering || focused != nil || actions.contains(where: \.busy))
            }
        }
        .onHover { hovering = $0 }
    }
}
