// The targets of a host in the monitor panel.
//
// A host is claimed while the section is open, its panel is on screen and the window is visible, and again after a lock.
// The expanded target keeps its last content while it folds up. Only one is expanded at a time, the core knows which.
//
// The arrow keys move the focus between the targets and scroll to them, Return unfolds one. When the focused target or
// the one deleted here goes, the next one takes the focus, or the button that adds the first. The focus itself is gone
// by the time the rows change, so the section remembers who had it.
//
// An unfolded target counts as selected for the screen reader: SwiftUI knows no expanded state on macOS.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

extension LatencyStore {
    func repair(_ connection: String, _ action: RouteAction) {
        if action == .retry { update { $0.retry(connection: connection) } } else { installAgent(connection) }
    }
}

private enum LatencyStop: Hashable {
    case target(UInt32), add
}

struct LatencySection: View {
    let connection: String
    let expanded: Binding<Bool>
    @Environment(AppModel.self) private var app
    @FocusState private var stop: LatencyStop?
    @State private var held: UInt32?

    var body: some View {
        let panel = app.latency.panel(connection)
        PanelShell(title: widgetTitle(id: "targets"), meta: panel.rows.isEmpty ? nil : String(panel.count), monitor: true,
                   expanded: expanded, expansionRows: panel.rows.count) {
            if !panel.rows.isEmpty {
                IconButton(symbol: .plus, label: panel.add, size: .inline, help: panel.addHint, action: add, identifier: "latency-add")
                    .disabled(!panel.canAdd)
            }
        } content: {
            if let missing = panel.missing {
                LatencyMissingLines(missing: missing, connection: connection)
            } else if let empty = panel.empty {
                LatencyMessage(text: empty) {
                    Button(action: add) { Label(panel.add, icon: .plus) }.focused($stop, equals: .add).accessibilityIdentifier("latency-add-first")
                }
            } else if panel.loading {
                LatencyMessage(text: L("ui-monitor-fetching")) {}
            } else {
                LatencyTable(connection: connection, panel: panel, stop: $stop) { held = $0 }
            }
        }
        .onChange(of: panel.rows.map(\.id)) { old, new in
            guard let held, let index = old.firstIndex(of: held), !new.contains(held) else { return }
            self.held = nil
            stop = new.isEmpty ? .add : .target(new[min(index, new.count - 1)])
        }
        .onChange(of: stop) {
            if case .target(let id) = stop { held = id } else if panel.rows.contains(where: { $0.id == held }) { held = nil }
        }
        .latencyClaim(expanded.wrappedValue ? .host(connection) : nil)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("monitor-targets")
    }

    private func add() {
        app.latency.update { $0.openForm(connection: connection, target: .new) }
    }
}

private struct LatencyMessage<Action: View>: View {
    let text: String
    @ViewBuilder let action: () -> Action
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(text).foregroundStyle(theme.color(.textSecondary)).fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("latency-message")
            action().buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        }
        .font(Font(theme.font(.small)))
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, theme.spacing(3)).padding(.bottom, theme.spacing(2))
    }
}

private struct LatencyMissingLines: View {
    let missing: LatencyMissing
    let connection: String
    @Environment(AppModel.self) private var app

    var body: some View {
        LatencyMessage(text: missing.text) {
            if let failure = missing.failure { ErrorText(text: failure, role: .small).accessibilityIdentifier("latency-failure") }
            LatencyMissingButton(missing: missing) { app.latency.repair(connection, $0) }
        }
    }
}

struct LatencyMissingButton: View {
    let missing: LatencyMissing
    let press: (RouteAction) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if missing.installing {
            Spinner().frame(height: CGFloat(settings.theme.metrics.h24)).accessibilityIdentifier("latency-installing")
        } else if let action = missing.action {
            Button(L(action.titleID)) { press(action) }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .accessibilityIdentifier("latency-\(action == .retry ? "retry" : "install")")
        }
    }
}

private struct LatencyTable: View {
    let connection: String
    let panel: LatencyPanel
    let stop: FocusState<LatencyStop?>.Binding
    let deleted: (UInt32) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        let font = Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .regular)
        let columns = panel.columns
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                Text(columns.target).monitorText(font, columns.target).frame(maxWidth: .infinity, alignment: .leading)
                Text(columns.hour).minimumScaleFactor(0.8).monitorText(font, columns.hour).frame(width: 56 * scale, alignment: .leading)
                Text(columns.loss).monitorText(font, columns.loss).frame(width: 44 * scale, alignment: .trailing)
                Text(columns.delay).monitorText(font, columns.delay).frame(width: 52 * scale, alignment: .trailing)
            }
            .lineLimit(1)
            .foregroundStyle(theme.color(.textTertiary))
            .padding(.horizontal, theme.spacing(3))
            .frame(height: 22 * scale)
            .accessibilityHidden(true)
            .modifier(ExpansionRow(index: 0))
            ForEach(panel.rows.indexed, id: \.element.id) { index, line in
                LatencyRow(connection: connection, columns: columns, line: line, detail: panel.expanded.flatMap { $0.id == line.id ? $0 : nil },
                           stop: stop) { deleted(line.id) }
                    .modifier(ExpansionRow(index: index + 1))
            }
            if let error = panel.error {
                ErrorText(text: error, role: .small)
                    .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(0))
                    .accessibilityIdentifier("latency-error")
            }
        }
        .onMoveCommand { direction in
            guard case .target(let id) = stop.wrappedValue else { return }
            if let next = panel.rows.map(\.id).neighbour(of: id, moving: direction, vertical: true) { stop.wrappedValue = .target(next) }
        }
    }
}

private struct LatencyRow: View {
    let connection: String
    let columns: LatencyColumns
    let line: LatencyLine
    let detail: LatencyDetail?
    let stop: FocusState<LatencyStop?>.Binding
    let deleted: () -> Void
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @State private var last: LatencyDetail?

    var body: some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        let open = detail != nil
        let font = theme.font(.small, weight: open ? .semibold : .regular)
        VStack(spacing: 0) {
            Button(action: toggle) {
                HStack(spacing: theme.spacing(1)) {
                    DisclosureCaret(open: open, size: CGFloat(theme.metrics.count))
                        .foregroundStyle(theme.color(.textTertiary))
                        .frame(width: CGFloat(theme.metrics.iconSmall))
                    Text(verbatim: line.name).lineLimit(1).truncationMode(.middle).monitorText(font, line.name)
                        .foregroundStyle(theme.color(open ? .textEmphasis : .text))
                        .rokanTooltip(line.name, when: .truncated)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.leading, -theme.spacing(0))
                    LatencySpark(values: line.spark, theme: theme).equatable()
                    value(line.loss, width: 44 * scale)
                    value(line.delay, width: 52 * scale)
                }
                .padding(.horizontal, theme.spacing(3))
                .frame(height: 24 * scale)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .focused(stop, equals: .target(line.id))
            .onKeyPress(.return, phases: .down) { _ in
                toggle()
                return .handled
            }
            .background { ScrollReach(key: stop.wrappedValue == .target(line.id) ? line.id : nil, place: \.bounds).accessibilityHidden(true) }
            .accessibilityLabel(line.name)
            .accessibilityValue([line.loss.map { "\(columns.loss) \($0.text)" }, "\(columns.delay) \(line.delay.text)"].compactMap(\.self).joined(separator: ", "))
            .accessibilityHint(L(open ? "ui-group-collapse" : "ui-group-expand"))
            .accessibilityAddTraits(open ? .isSelected : [])
            .accessibilityIdentifier("latency-target-\(line.id)")
            Expansion(open: open) {
                if let detail = detail ?? last { LatencyDetailView(connection: connection, name: line.name, detail: detail, deleted: deleted) }
            }
        }
        .onChange(of: detail, initial: true) { if let detail { last = detail } }
    }

    private func toggle() {
        app.latency.update { $0.expand(connection: connection, id: detail == nil ? line.id : nil) }
    }

    private func value(_ value: LatencyValue?, width: CGFloat) -> some View {
        let theme = settings.theme
        return Text(verbatim: value?.text ?? "").lineLimit(1).minimumScaleFactor(0.8).monitorText(theme.font(.small), value?.text ?? "")
            .foregroundStyle(theme.color((value?.tone ?? .plain).color))
            .frame(width: width, alignment: .trailing)
    }
}

private struct LatencyDetailView: View {
    let connection: String
    let name: String
    let detail: LatencyDetail
    let deleted: () -> Void
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                ScrollView(.horizontal, showsIndicators: false) {
                    SegControl(labelID: "ui-monitor-range", choices: detail.ranges.map {
                        Choice(value: $0.range, title: $0.text, identifier: "latency-range-\($0.range)")
                    }, selected: detail.range, size: .compact) { range in
                        app.latency.update { $0.setRange(connection: connection, range: range) }
                    }
                    .fixedSize()
                }
                .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
                .padding(.trailing, theme.spacing(0))
                IconButton(symbol: .path, label: L("ui-route-open"), size: .inline, action: { window.route = detail.route }, identifier: "latency-route")
                IconButton(symbol: .pencilSimple, label: L("ui-latency-edit"), size: .inline, action: {
                    app.latency.update { $0.openForm(connection: connection, target: .edit(id: detail.id)) }
                }, identifier: "latency-edit")
                IconButton(symbol: .trash, label: L("ui-fw-delete"), size: .inline, action: delete, identifier: "latency-delete")
            }
            .padding(.leading, theme.spacing(3)).padding(.trailing, theme.spacing(1))
            .frame(height: CGFloat(theme.metrics.h32))
            LatencyHistory(detail: detail, label: name, identifier: "latency-chart", inset: theme.spacing(3)) { app.latency.hover(connection, $0) }
                .padding(.bottom, theme.spacing(1))
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("latency-detail")
    }

    private func delete() {
        guard let deletion = app.latency.deletion(connection, detail.id) else { return }
        let confirmation = Confirmation(
            title: deletion.title, message: deletion.text, action: L("ui-delete"), cancel: L("ui-cancel"), identifier: "latency-delete"
        )
        Task {
            guard await confirmer.confirm(confirmation) else { return }
            deleted()
            app.latency.update { $0.confirmDelete(connection: connection, id: detail.id) }
        }
    }
}

struct LatencyHistory: View {
    let detail: LatencyDetail
    let label: String
    let identifier: String
    let inset: CGFloat
    var face = ThemeColorName.panel
    let read: @MainActor (UInt32) -> LatencyReading?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            LatencyChartView(chart: detail.chart, label: label, value: detail.summary.spoken, identifier: identifier, face: face, read: read)
                .overlay {
                    if detail.loading {
                        Text(L("ui-monitor-fetching")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).allowsHitTesting(false)
                    }
                }
            if let note = detail.note {
                Group {
                    if detail.noteAlert { ErrorText(text: note, role: .small) }
                    else { Text(note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary)) }
                }
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, inset).padding(.top, theme.spacing(1)).padding(.bottom, theme.spacing(0))
                .accessibilityIdentifier("latency-note")
            }
            LatencyFacts(facts: detail.summary).padding(.horizontal, inset).padding(.top, theme.spacing(1))
        }
    }
}

private struct LatencyFacts: View {
    let facts: [LatencyFact]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: 0) {
            ForEach(facts, id: \.label) { fact in
                VStack(alignment: .leading, spacing: 0) {
                    Text(fact.label)
                        .font(Font(Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .regular)))
                        .foregroundStyle(theme.color(.textTertiary))
                    Text(fact.value.text).font(Font(theme.font(.small))).numeric().foregroundStyle(theme.color(fact.value.tone.color))
                }
                .lineLimit(1)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityElement(children: .combine)
            }
        }
    }
}

struct LatencySourceMenu: View {
    let source: LatencySource
    let connection: String
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        if let loss = source.loss {
            Text(loss.text).monitorText(theme.font(.small), loss.text).foregroundStyle(theme.color(loss.tone.color)).fixedSize()
                .accessibilityIdentifier("latency-source-loss")
        }
        Spacer(minLength: 0)
        if !source.targets.isEmpty {
            RokanMenu(title: widgetTitle(id: "latency"), indicator: true) {
                MenuEntry.choice(title: source.local, checked: source.id == nil, identifier: "latency-source-local") { choose(nil) }
                MenuEntry.header(source.heading)
                for target in source.targets {
                    MenuEntry.choice(title: target.name, checked: source.id == target.id, identifier: "latency-source-\(target.id)") { choose(target.id) }
                }
            } label: {
                Text(source.name).monitorText(theme.font(.small), source.name).lineLimit(1).truncationMode(.middle)
            }
            .foregroundStyle(theme.color(.textSecondary))
            .padding(.trailing, theme.spacing(1))
            .accessibilityLabel(widgetTitle(id: "latency"))
            .accessibilityValue(source.name)
            .accessibilityIdentifier("latency-source")
        }
    }

    private func choose(_ id: UInt32?) {
        app.latency.update { $0.setSource(connection: connection, id: id) }
    }
}
