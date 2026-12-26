// Shared table column chooser, a popover that a secondary click on the table's header opens at the pointer. The header is
// the first h28 of the view that choosesColumns is put on. Where the header can change under the open chooser, as the
// overview does between its cards and its table, opensColumns goes on every header and columnChooser on what stays around
// them, so that the chooser keeps its place. Without a table, over the desktop cards alone, only the options
// and the columns the cards read stay, which have no order to change. Priority-zero columns must remain visible. Use a
// window cancel equivalent so Escape works even when keyboard navigation is off and the panel cannot take focus.
import RokanKit
import SwiftUI

struct ChooserOption {
    let label: String
    let identifier: String
    let on: Bool
    var hint = ""
    let save: @MainActor (Bool) async -> Void
}

struct ColumnChooser: View {
    let identifier: String
    let record: ColumnRecord
    var hosts: HostActions?
    var table = true
    var option: ChooserOption?
    var lead: ChooserOption?
    let close: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @Environment(\.popoverRoom) private var room

    var body: some View {
        let theme = settings.theme
        let separator = CGFloat(theme.metrics.separator) / displayScale
        VStack(spacing: 0) {
            FittedScroll(height: room - CGFloat(theme.metrics.h24) - 3 * theme.spacing(1)) { list(theme, separator: separator) }
                .padding(.bottom, theme.spacing(1))
            if table {
                HStack {
                    Button(L("ui-columns-reset")) { Task { await record.reset() } }
                        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                        .accessibilityIdentifier("columns-reset")
                    if let hosts {
                        Spacer(minLength: 0)
                        Button(L("ui-host-size-columns")) { hosts.fitColumns() }
                            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                            .accessibilityIdentifier("columns-fit")
                    }
                }
                .fixedSize(horizontal: false, vertical: true)
            }
        }
        .cancelsOnEscape(close)
        .frame(minWidth: CGFloat(theme.metrics.sidebarWidth))
        .padding(theme.spacing(1))
        .fixedSize(horizontal: true, vertical: false)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }

    private func list(_ theme: Theme, separator: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if let lead {
                HStack(spacing: theme.spacing(2)) {
                    Text(lead.label).font(Font(theme.font(.body))).foregroundStyle(theme.color(.text)).accessibilityHidden(true)
                    Spacer(minLength: 0)
                    SavingToggle(title: lead.label, on: lead.on, save: lead.save)
                        .toggleStyle(RokanToggle())
                        .accessibilityIdentifier(lead.identifier)
                }
                .frame(height: CGFloat(theme.metrics.h28))
                .rokanTooltip(lead.hint)
                Rectangle().fill(theme.color(.separator)).frame(height: separator)
            }
            Text(L(hosts == nil || !table ? "ui-columns-visible" : "ui-host-columns"))
                .font(Font(theme.font(.small, weight: .semibold)))
                .foregroundStyle(theme.color(.textTertiary))
                .frame(height: CGFloat(theme.metrics.h28))
                .accessibilityAddTraits(.isHeader)
            let columns = record.columns().filter {
                !$0.def.title.isEmpty && (hosts == nil || $0.id != "actions") && (table || DesktopCards.reads.contains($0.id))
            }
            DragRows(items: columns, id: \.id, move: { from, to in
                Task { await record.moveColumn(columns[from].id, by: to - from) }
            }) { _, column in
                let height = CGFloat(theme.metrics.h28)
                HStack(spacing: theme.spacing(1)) {
                    if table, column.id != "actions" {
                        DragGrip()
                            .frame(width: CGFloat(theme.metrics.iconSmall), height: height)
                            .focusable()
                            .modifier(MovableHeading())
                            .accessibilityLabel(column.def.title)
                    }
                    SavingToggle(title: column.def.title, on: column.visible) { await record.setVisible(column.id, $0) }
                        .toggleStyle(RokanCheckbox())
                        .fixedSize()
                        .disabled(column.def.priority == 0)
                        .accessibilityIdentifier("columns-\(column.id)")
                    Spacer(minLength: 0)
                    if column.def.priority == 0 {
                        Text(L("ui-columns-fixed")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    }
                }
                .frame(height: height)
            }
            Rectangle()
                .fill(theme.color(.separator))
                .frame(height: separator)
            if let option {
                SavingToggle(title: option.label, on: option.on, save: option.save)
                    .toggleStyle(RokanCheckbox())
                    .accessibilityIdentifier(option.identifier)
                    .frame(height: CGFloat(theme.metrics.h28))
            }
        }
    }
}

extension ColumnChooser {
    init(actions: HostActions, table: Bool, close: @escaping @MainActor () -> Void) {
        self.init(
            identifier: "overview-columns-panel", record: actions.record, hosts: actions, table: table,
            option: ChooserOption(
                label: L("ui-columns-grouped"), identifier: "columns-grouped",
                on: actions.hosts.snapshot.grouped, save: actions.setGrouped
            ),
            lead: actions.model.desktops.any ? ChooserOption(
                label: L("desktop-cards-option"), identifier: "columns-desktops", on: actions.settings.desktopCards, hint: L("desktop-metrics-note")
            ) { actions.settings.setDesktopCards($0) } : nil,
            close: close
        )
    }
}

extension View {
    func choosesColumns(_ chooser: @escaping @MainActor (_ close: @escaping @MainActor () -> Void) -> ColumnChooser) -> some View {
        modifier(ChooserAnchor(chooser: chooser))
    }

    func opensColumns(at point: Binding<CGPoint?>) -> some View {
        modifier(ChooserTrigger(point: point))
    }

    func columnChooser(
        at point: Binding<CGPoint?>, _ chooser: @escaping @MainActor (_ close: @escaping @MainActor () -> Void) -> ColumnChooser
    ) -> some View {
        overlay {
            Color.clear.allowsHitTesting(false).accessibilityHidden(true).anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
                guard let place = point.wrappedValue else { return nil }
                let close = { @MainActor in point.wrappedValue = nil }
                return DropdownRequest(
                    anchor: anchor, choices: [], selected: "", panel: nil, close: { _ in close() }, dismiss: close, point: place,
                    popover: { AnyView(chooser(close)) }
                )
            }
        }
        .coordinateSpace(.named(ChooserTrigger.space))
    }
}

private struct ChooserAnchor: ViewModifier {
    let chooser: @MainActor (_ close: @escaping @MainActor () -> Void) -> ColumnChooser
    @State private var point: CGPoint?

    func body(content: Content) -> some View {
        content.opensColumns(at: $point).columnChooser(at: $point, chooser)
    }
}

private struct ChooserTrigger: ViewModifier {
    nonisolated static let space = "columns"
    @Binding var point: CGPoint?
    @Environment(SettingsStore.self) private var settings
    @State private var origin = CGPoint.zero

    func body(content: Content) -> some View {
        content
            .onMenuKey {
                point = origin
                return true
            }
            .accessibilityAction(.showMenu) { point = origin }
            .overlay(alignment: .top) {
                ContextClick { point = CGPoint(x: origin.x + $0.x, y: origin.y + $0.y) }
                    .frame(height: CGFloat(settings.theme.metrics.h28))
                    .accessibilityHidden(true)
                    .onGeometryChange(for: CGPoint.self) { $0.frame(in: .named(Self.space)).origin } action: { origin = $0 }
            }
    }
}
