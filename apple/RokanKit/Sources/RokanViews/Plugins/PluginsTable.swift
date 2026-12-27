// The list of plugins. The arrow keys move the selection together with the focus, also from the button of a row. Without Full
// Keyboard Access only the selected row, or else the first, takes the focus. The search can hide the selected one.
import RokanCore
import RokanKit
import SwiftUI

struct PluginsTable: View {
    enum Focus: Hashable {
        case row(String), button(String)

        var id: String {
            switch self {
            case .row(let id), .button(let id): id
            }
        }
    }

    let rows: [PluginEntry]
    let selected: String?
    @Environment(PluginsStore.self) private var plugins
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @FocusState private var focused: Focus?
    private var theme: Theme { settings.theme }

    static func widths(_ width: CGFloat, theme: Theme, narrow: Bool) -> [CGFloat] {
        var widths = pluginColumns(table: .list, kinds: [], width: Float(width), scale: theme.metrics.scale).map { CGFloat($0) }
        if narrow, widths[1] > 0 {
            widths[4] += widths[1] + theme.spacing(1)
            widths[1] = 0
        }
        return widths
    }

    var body: some View {
        GeometryReader { geometry in
            let widths = Self.widths(geometry.size.width, theme: theme, narrow: window.dockAuto["plugins"]?.contains(.leading) == true)
            VStack(spacing: 0) {
                PanelTableRow(header: true) {
                    Text(L("plugin-view-name")).frame(width: widths[0], alignment: .leading)
                    if widths[1] > 0 { Text(L("plugin-view-summary")).frame(width: widths[1], alignment: .leading) }
                    Text(L("ui-plugins-place")).frame(width: widths[2], alignment: .leading)
                    Text(L("plugin-view-source")).frame(width: widths[3], alignment: .leading)
                    Text(L("plugin-view-status"))
                }
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            ForEach(rows, id: \.id) { row in
                                item(row, widths).id(row.id)
                            }
                            PluginsCatalogNote()
                        }
                        .overlayScrollers(fade: .background)
                    }
                    .onMoveCommand { direction in
                        if let next = rows.map(\.id).neighbour(of: focused?.id ?? selected ?? "", moving: direction, vertical: true) {
                            proxy.scrollTo(next)
                            select(next)
                        }
                    }
                }
            }
        }
    }

    private func select(_ id: String) {
        plugins.update { $0.select(id: id) }
        focused = .row(id)
    }

    private func item(_ row: PluginEntry, _ widths: [CGFloat]) -> some View {
        let quiet = theme.color(.textTertiary)
        let absent = !row.busy && row.dot == .offline
        let cells = HStack(spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                Image(plugin: row.icon).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(quiet)
                Text(verbatim: row.name).truncationMode(.middle).rokanTooltip(row.name, when: .truncated)
            }
            .frame(width: widths[0], alignment: .leading)
            if widths[1] > 0 { cell(row.summary, widths[1]) }
            cell(row.place, widths[2])
            cell(row.source, widths[3])
            HStack(spacing: theme.spacing(1)) {
                if row.busy { Spinner() } else { StatusDot(state: DotState(row.dot)) }
                Text(verbatim: row.status).foregroundStyle(absent || row.busy ? quiet : theme.color(.text))
                    .rokanTooltip(row.status, when: .truncated).layoutPriority(1)
                if let note = row.note {
                    Text(verbatim: note).foregroundStyle(row.dot == .alert ? theme.color(.textAlert) : quiet).rokanTooltip(note, when: .truncated)
                }
            }
            .frame(width: widths[4], alignment: .leading)
        }
        .contentShape(Rectangle())
        return PanelTableRow(selected: row.id == selected) {
            Button { select(row.id) } label: { cells }
                .buttonStyle(.plain)
                .onKeyPress(.return) {
                    select(row.id)
                    return .handled
                }
                .focusable(interactions: row.id == (rows.contains { $0.id == selected } ? selected : rows.first?.id) ? .edit : .activate)
                .focused($focused, equals: .row(row.id))
                .accessibilityLabel(Text(verbatim: [row.name, row.summary, row.place, row.source, row.status, row.note].compactMap(\.self).joined(separator: ", ")))
                .accessibilityAddTraits(row.id == selected ? .isSelected : [])
                .accessibilityIdentifier("plugin-row-\(row.id)")
            HStack(spacing: 0) {
                if let button = row.button {
                    PluginCommandButton(button: button, identifier: "plugin-button-\(row.id)") {
                        plugins.update {
                            $0.select(id: row.id)
                            $0.run(id: row.id, command: button.command, host: nil)
                        }
                    }
                    .accessibilityHint(Text(verbatim: row.name))
                    .focused($focused, equals: .button(row.id))
                }
            }
            .frame(width: widths[5], alignment: .trailing)
        }
    }

    private func cell(_ text: String, _ width: CGFloat) -> some View {
        Text(verbatim: text).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(text, when: .truncated)
            .frame(width: width, alignment: .leading)
    }
}
