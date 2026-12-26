// The delays between the hosts of the list: a row for each start, a column for each end, in the order of the list.
//
// Rows and columns have fixed sizes, so only the cells in view are built, between spaces for the others. The header
// and the first column are moved against the scrolling and need no second scroll view. A row that cannot be read shows
// its reason across the width in view and stays in place with its name.
//
// The focus lies behind the cells, or the buttons among them would draw the ring of their focused parent. The ring of a
// name or a cell stays inside it, as its neighbours cover what lies around it.
//
// The arrow keys move one position over names, cells and the button of a row without cells, past the cells of a host
// with itself: the cell to its left takes the position. Return and Space do what a click does, but a position that is not
// wholly in view, also under the header, is only brought back by the first press. The position is kept by the hosts it
// belongs to, so it stays with them when others appear, and falls to the row that takes the place of its own.
//
// The popover belongs to the cell it was opened from, also after the other way was chosen in it. It has no life of its
// own: it is closed when that cell goes or is no longer built, and with the window. The grid goes with the last row, so
// whether the cell is still there is decided outside of it. The focus returns to the grid before a dialog opens from it,
// so it is there when the dialog closes.
//
// Where the popover has less room than it needs, its history scrolls and its buttons stay.
//
// The place that is scrolled into view includes the header and the first column, or they would cover it. AppKit scrolls
// to it: scrollTo without an anchor leaves a scroll view of two axes as it is.
import RokanCore
import RokanKit
import SwiftUI

struct LatencyMatrixView: View {
    let actions: HostActions
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(WindowState.self) private var window

    var body: some View {
        let matrix = app.latency.matrix(hosts.shown())
        VStack(spacing: 0) {
            OverviewNote {
                Text(matrix.note).accessibilityIdentifier("latency-matrix-note")
            } trailing: {
                if let hidden = matrix.hidden { Text(hidden).accessibilityIdentifier("latency-matrix-hidden") }
            }
            if !matrix.rows.isEmpty { MatrixGrid(matrix: matrix, selected: hosts.selected?.id, actions: actions) }
            if matrix.rows.isEmpty { Spacer(minLength: 0) }
        }
        .latencyClaim(.matrix)
        .onChange(of: app.latency.opened.map { matrix.place($0) != nil }) { _, there in
            if there == false { app.latency.closeCell() }
        }
        .onChange(of: window.visible) { if !window.visible { app.latency.closeCell() } }
        .onDisappear { app.latency.closeCell() }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("latency-matrix")
    }
}

private extension LatencyMatrix {
    func place(_ pair: LatencyPair) -> (row: Int, column: Int)? {
        guard let row = rows.firstIndex(where: { $0.connection == pair.from }), rows[row].missing == nil,
              let column = columns.firstIndex(where: { $0.connection == pair.to }), rows[row].cells[column].state == .target else { return nil }
        return (row, column)
    }
}

private enum MatrixStop: Equatable {
    case name, action, cell(String)
}

private struct MatrixSpot: Equatable {
    var row: String
    var stop = MatrixStop.name
}

private enum MatrixAction {
    case repair(RouteAction), connect(HostRow, HostRowAction)
}

struct MatrixWindow: Equatable {
    var rows = 0..<0
    var columns = 0..<0
    var wholeRows = 0..<0
    var wholeColumns = 0..<0
    var moved = false

    init() {}

    init(_ visible: CGRect, size: MatrixSize) {
        let down = (visible.minY, visible.maxY - size.header, size.row), across = (visible.minX, visible.maxX - size.first, size.column)
        rows = Self.range(down)
        columns = Self.range(across)
        wholeRows = Self.whole(down)
        wholeColumns = Self.whole(across)
        moved = visible.minX >= 1
    }

    private static func range(_ span: (start: CGFloat, end: CGFloat, step: CGFloat)) -> Range<Int> {
        let first = max(0, Int(span.start / span.step))
        return first..<max(first, Int((span.end / span.step).rounded(.up)))
    }

    private static func whole(_ span: (start: CGFloat, end: CGFloat, step: CGFloat)) -> Range<Int> {
        let first = max(0, Int(((span.start - 1) / span.step).rounded(.up)))
        return first..<max(first, Int((span.end + 1) / span.step))
    }
}

struct MatrixSize: Equatable {
    let first: CGFloat
    let column: CGFloat
    let header: CGFloat
    let row: CGFloat

    init(_ theme: Theme) {
        let scale = CGFloat(theme.metrics.scale)
        first = 176 * scale
        column = 120 * scale
        header = CGFloat(theme.metrics.h28)
        row = CGFloat(theme.metrics.h44)
    }
}

private struct MatrixGrid: View {
    let matrix: LatencyMatrix
    let selected: String?
    let actions: HostActions
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @State private var window = MatrixWindow()
    @State private var spot: MatrixSpot?
    @State private var reveal = 0
    @FocusState private var focused: Bool

    var body: some View {
        let theme = settings.theme
        let size = MatrixSize(theme)
        let rows = window.rows.clamped(to: matrix.rows.indices)
        let columns = window.columns.clamped(to: matrix.columns.indices)
        let current = focused ? reached : nil
        GeometryReader { proxy in
            let view = proxy.size
            ScrollView([.horizontal, .vertical]) {
                VStack(alignment: .leading, spacing: 0) {
                    header(columns, size: size).pinned(.vertical).zIndex(1)
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(rows, id: \.self) { index in
                            line(matrix.rows[index], columns: columns, current: current, size: size, width: view.width)
                        }
                    }
                    .padding(.top, CGFloat(rows.lowerBound) * size.row)
                    .frame(height: CGFloat(matrix.rows.count) * size.row, alignment: .top)
                    if let empty = matrix.empty {
                        VStack(alignment: .leading, spacing: 0) {
                            Text(empty)
                            if let hint = matrix.emptyHint { Text(hint) }
                        }
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .padding(theme.spacing(2))
                        .pinned(.horizontal)
                        .accessibilityElement(children: .combine)
                        .accessibilityIdentifier("latency-matrix-empty")
                    }
                }
                .frame(width: max(view.width, size.first + CGFloat(matrix.columns.count) * size.column), alignment: .leading)
                .frame(minHeight: view.height, alignment: .top)
                .onGeometryChange(for: MatrixWindow.self) { proxy in
                    MatrixWindow(proxy.bounds(of: .scrollView) ?? .zero, size: size)
                } action: { window = $0 }
                .background { ScrollReach(key: reveal) { view in reached.flatMap { place($0, visible: view.visibleRect, size: size) } }.accessibilityHidden(true) }
                .overlayScrollers()
            }
        }
        .background { Color.clear.focusable(interactions: .edit).focused($focused).focusEffectDisabled() }
        .onMoveCommand(perform: move)
        .onKeyPress(keys: [.return, .space], phases: .down) { _ in
            guard let reached else { return .ignored }
            if shown(reached) { activate(reached) } else { reveal += 1 }
            return .handled
        }
        .onChange(of: app.latency.opened.flatMap(matrix.place).map { rows.contains($0.row) && columns.contains($0.column) }) { _, built in
            if built == false { app.latency.closeCell() }
        }
        .onChange(of: matrix) { old, _ in follow(old) }
        .onChange(of: focused) { if focused, spot == nil { enter() } }
    }

    private func header(_ columns: Range<Int>, size: MatrixSize) -> some View {
        let theme = settings.theme
        return HStack(spacing: 0) {
            Text(matrix.start)
                .padding(.leading, theme.spacing(2))
                .frame(width: size.first, height: size.header, alignment: .leading)
                .background(theme.color(.panel))
                .modifier(MatrixEdge(shown: window.moved))
                .pinned(.horizontal)
                .zIndex(1)
            space(columns, size: size)
            ForEach(columns, id: \.self) { index in
                let name = matrix.columns[index].name
                Text(verbatim: name).lineLimit(1).truncationMode(.middle).rokanTooltip(name, when: .truncated)
                    .padding(.leading, theme.spacing(1)).padding(.trailing, theme.spacing(3))
                    .frame(width: size.column, alignment: .trailing)
            }
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(.textSecondary))
        .frame(maxWidth: .infinity, alignment: .leading)
        .frame(height: size.header)
        .background(theme.color(.panel))
        .hairlineBelow()
        .accessibilityHidden(true)
    }

    private func space(_ columns: Range<Int>, size: MatrixSize) -> some View {
        Color.clear.frame(width: CGFloat(columns.lowerBound) * size.column, height: 0)
    }

    private func line(_ row: LatencyMatrixRow, columns: Range<Int>, current: MatrixSpot?, size: MatrixSize, width: CGFloat) -> some View {
        let theme = settings.theme
        let chosen = row.connection == selected
        let name = MatrixSpot(row: row.connection), button = MatrixSpot(row: row.connection, stop: .action)
        return HStack(spacing: 0) {
            HStack(spacing: 0) {
                MatrixName(row: row, selected: chosen, current: current == name) { pick(name) }
                    .frame(width: size.first)
                if let missing = row.missing {
                    HStack(spacing: theme.spacing(1)) {
                        Group {
                            if let failure = missing.failure { ErrorText(text: failure) }
                            else { Text(missing.text).foregroundStyle(theme.color(.textTertiary)) }
                        }
                        .lineLimit(2)
                        Spacer(minLength: 0)
                        Group {
                            if row.connected {
                                LatencyMissingButton(missing: missing) { _ in pick(button) }
                            } else if case .connect(_, let action) = action(row) {
                                Button(L(action.label)) { pick(button) }
                                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                                    .accessibilityIdentifier("latency-\(action.rawValue)-\(row.connection)")
                            }
                        }
                        .focusable(false)
                        .focusRing(current == button, theme: theme, radius: CGFloat(theme.metrics.radius))
                    }
                    .font(Font(theme.font(.body)))
                    .padding(.leading, theme.spacing(1)).padding(.trailing, theme.spacing(3))
                    .frame(width: max(0, width - size.first))
                }
            }
            .frame(height: size.row)
            .background(theme.color(chosen ? .selectionRow : .background))
            .background(theme.color(.background))
            .modifier(MatrixEdge(shown: window.moved && row.missing == nil))
            .pinned(.horizontal)
            .zIndex(1)
            if row.missing == nil {
                space(columns, size: size)
                ForEach(columns, id: \.self) { index in
                    let pair = LatencyPair(from: row.connection, to: matrix.columns[index].connection)
                    let place = MatrixSpot(row: pair.from, stop: .cell(pair.to))
                    MatrixCell(start: row.name, end: matrix.columns[index].name, cell: row.cells[index], add: matrix.add,
                               current: current == place, opened: app.latency.opened == pair) { pick(place) }
                        .frame(width: size.column, height: size.row)
                        .rokanPopover(isPresented: popover(pair)) { LatencyCellPopover(matrix: matrix, close: close) }
                        .accessibilityIdentifier("latency-cell-\(pair.from)-\(pair.to)")
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(chosen ? theme.color(.selectionRow) : .clear)
        .hairlineBelow()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("latency-row-\(row.connection)")
    }

    private func row(_ id: String) -> LatencyMatrixRow? { matrix.rows.first { $0.connection == id } }

    private func column(_ stop: MatrixStop) -> Int? {
        guard case .cell(let id) = stop else { return nil }
        return matrix.columns.firstIndex { $0.connection == id }
    }

    private func place(_ spot: MatrixSpot, visible: CGRect, size: MatrixSize) -> CGRect? {
        guard let row = matrix.rows.firstIndex(where: { $0.connection == spot.row }) else { return nil }
        let across = column(spot.stop).map { (CGFloat($0) * size.column, size.first + size.column) } ?? (visible.minX, visible.width)
        return CGRect(x: across.0, y: CGFloat(row) * size.row, width: across.1, height: size.header + size.row)
    }

    private func shown(_ spot: MatrixSpot) -> Bool {
        matrix.rows.firstIndex { $0.connection == spot.row }.map(window.wholeRows.contains) == true
            && column(spot.stop).map(window.wholeColumns.contains) != false
    }

    private var reached: MatrixSpot? { spot.flatMap { reached($0, in: matrix) } }

    private func reached(_ spot: MatrixSpot, in matrix: LatencyMatrix) -> MatrixSpot? {
        guard let row = matrix.rows.first(where: { $0.connection == spot.row }) else { return nil }
        guard row.missing == nil else { return MatrixSpot(row: spot.row, stop: spot.stop != .name && action(row) != nil ? .action : .name) }
        let cell = matrix.columns.firstIndex { .cell($0.connection) == spot.stop }.flatMap { row.cells[...$0].lastIndex { $0.state != .own } }
        return MatrixSpot(row: spot.row, stop: cell.map { .cell(matrix.columns[$0].connection) } ?? .name)
    }

    private func enter() {
        spot = (matrix.rows.first { $0.connection == selected } ?? matrix.rows.first).map { MatrixSpot(row: $0.connection) }
        reveal += 1
    }

    private func follow(_ old: LatencyMatrix) {
        guard let spot, let last = reached(spot, in: old), let index = old.rows.firstIndex(where: { $0.connection == last.row }),
              let row = row(last.row) ?? matrix.rows.dropFirst(index).first ?? matrix.rows.last else { return }
        self.spot = reached(MatrixSpot(row: row.connection, stop: last.stop), in: matrix)
    }

    private func close() {
        app.latency.closeCell()
        focused = true
    }

    private func popover(_ pair: LatencyPair) -> Binding<Bool> {
        Binding { app.latency.opened == pair } set: { if !$0 { close() } }
    }

    private func action(_ row: LatencyMatrixRow) -> MatrixAction? {
        guard let missing = row.missing else { return nil }
        guard !row.connected else { return missing.installing ? nil : missing.action.map { .repair($0) } }
        guard let host = hosts.host(row.connection), case let action = HostRowAction.primary(host.status), action != .terminal else { return nil }
        return .connect(host, action)
    }

    private func pick(_ place: MatrixSpot) {
        spot = place
        focused = true
        reveal += 1
        activate(place)
    }

    private func activate(_ place: MatrixSpot) {
        guard let row = row(place.row) else { return }
        switch place.stop {
        case .name: hosts.selected = hosts.hosts.row(id: row.connection)
        case .action:
            switch action(row) {
            case .repair(let action): app.latency.repair(row.connection, action)
            case .connect(let host, _): Task { await actions.connection(host) }
            case nil: break
            }
        case .cell(let end):
            guard let column = column(place.stop), row.missing == nil else { return }
            switch row.cells[column].state {
            case .target: app.latency.openCell(LatencyPair(from: row.connection, to: end))
            case .empty: app.latency.update { $0.openForm(connection: row.connection, target: .host(connection: end)) }
            case .own, .loading: break
            }
        }
    }

    private func stops(_ row: LatencyMatrixRow) -> [MatrixStop] {
        guard row.missing == nil else { return action(row) == nil ? [.name] : [.name, .action] }
        return [.name] + zip(row.cells, matrix.columns).compactMap { $0.state == .own ? nil : .cell($1.connection) }
    }

    private func move(_ direction: MoveCommandDirection) {
        guard var next = spot, let reached, let row = row(reached.row) else { return enter() }
        if direction == .up || direction == .down {
            let ids = matrix.rows.map(\.connection)
            guard let id = ids.neighbour(of: next.row, moving: direction, vertical: true), let row = self.row(id) else { return }
            next.row = id
            if row.missing == nil, let cell = self.reached(next, in: matrix) { next = cell }
        } else {
            guard let stop = stops(row).neighbour(of: reached.stop, moving: direction) else { return }
            next.stop = stop
        }
        spot = next
        reveal += 1
    }
}

private struct MatrixName: View {
    let row: LatencyMatrixRow
    let selected: Bool
    let current: Bool
    let action: () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            StatusDot(state: row.connected ? .ok : .offline)
            Text(verbatim: row.name).lineLimit(1).truncationMode(.middle).rokanTooltip(row.name, when: .truncated)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.text))
        }
        .padding(.leading, theme.spacing(2)).padding(.trailing, theme.spacing(1))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .innerRing(current, theme: theme)
        .onTapGesture(perform: action)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(row.name)
        .accessibilityValue(L(row.connected ? "ui-host-status-connected" : "ui-host-status-idle"))
        .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
        .accessibilityAction(.default, action)
        .accessibilityIdentifier("latency-start-\(row.connection)")
    }
}

private struct MatrixCell: View {
    let start: String
    let end: String
    let cell: LatencyCell
    let add: String
    let current: Bool
    let opened: Bool
    let action: () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        let content = VStack(alignment: .trailing, spacing: 0) {
            if cell.state == .loading {
                Spinner()
            } else if cell.state == .empty && (hovering || current) {
                Button(add, action: action).buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).focusable(false)
            } else {
                Text(verbatim: cell.delay.text).font(Font(theme.font(.body))).foregroundStyle(theme.color(cell.delay.tone.color))
                if let loss = cell.loss {
                    Text(verbatim: loss.text)
                        .font(Font(Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .regular)))
                        .foregroundStyle(theme.color(loss.tone.color))
                }
            }
        }
        .numeric()
        .lineLimit(1)
        .padding(.leading, theme.spacing(1)).padding(.trailing, theme.spacing(3))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .trailing)
        .background(opened ? theme.color(.selectionRow) : hovering && cell.state == .target ? theme.color(.hoverRow) : .clear)
        .contentShape(Rectangle())
        .innerRing(current, theme: theme)
        let spoken = content.accessibilityElement(children: .ignore).accessibilityLabel("\(start), \(end)")
        if cell.state == .own {
            content.accessibilityHidden(true)
        } else if cell.state == .loading {
            spoken.accessibilityValue(L("ui-monitor-fetching"))
        } else {
            spoken
                .onHover { hovering = $0 }
                .onTapGesture { if cell.state == .target { action() } }
                .accessibilityValue([cell.delay.text, cell.loss?.text].compactMap(\.self).joined(separator: ", "))
                .accessibilityHint(cell.state == .empty ? add : "")
                .accessibilityAddTraits(opened ? [.isButton, .isSelected] : .isButton)
                .accessibilityAction(.default, action)
        }
    }
}

private struct LatencyCellPopover: View {
    let matrix: LatencyMatrix
    let close: () -> Void
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.popoverRoom) private var room

    var body: some View {
        if let cell = app.latency.cell { content(cell).frame(width: 320 * CGFloat(settings.theme.metrics.scale)) }
    }

    private func content(_ cell: LatencyCellDetail) -> some View {
        let theme = settings.theme
        let chosen = cell.ways.first(where: \.chosen)
        return VStack(alignment: .leading, spacing: 0) {
            FittedScroll(height: room - CGFloat(theme.metrics.h24) - 2 * theme.spacing(2)) {
                VStack(alignment: .leading, spacing: 0) {
                    caption(cell.hour)
                    VStack(spacing: 0) {
                        ForEach(cell.ways, id: \.from, content: way)
                    }
                    .padding(.horizontal, theme.spacing(0))
                    if let detail = cell.detail {
                        caption(cell.day)
                        LatencyHistory(detail: detail, label: chosen?.text ?? "", identifier: "latency-cell-chart", inset: theme.spacing(2),
                                       face: .panelRaised, read: app.latency.hoverCell)
                            .id(chosen?.from)
                    }
                }
            }
            HStack(spacing: theme.spacing(1)) {
                if let detail = cell.detail {
                    Button { leave { window.route = detail.route } } label: { Label(L("ui-route-open"), icon: .path) }
                        .accessibilityIdentifier("latency-cell-route")
                    Button { edit(chosen, target: .edit(id: detail.id)) } label: { Label(L("ui-latency-edit"), icon: .pencilSimple) }
                        .accessibilityIdentifier("latency-cell-edit")
                } else if let chosen, chosen.cell.state == .empty,
                          matrix.rows.contains(where: { $0.connection == chosen.from && $0.missing == nil }) {
                    Button(matrix.add) { edit(chosen, target: .host(connection: chosen.to)) }.accessibilityIdentifier("latency-cell-add")
                }
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .padding(theme.spacing(2))
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("latency-cell")
    }

    private func leave(_ next: () -> Void) {
        close()
        next()
    }

    private func edit(_ way: LatencyWay?, target: LatencyFormTarget) {
        guard let way else { return }
        leave { app.latency.update { $0.openForm(connection: way.from, target: target) } }
    }

    private func caption(_ text: String) -> some View {
        let theme = settings.theme
        return Text(text)
            .font(Font(Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .regular)))
            .foregroundStyle(theme.color(.textTertiary))
            .padding(.horizontal, theme.spacing(2)).padding(.top, theme.spacing(1)).padding(.bottom, theme.spacing(0))
    }

    private func way(_ way: LatencyWay) -> some View {
        let theme = settings.theme
        return Button { app.latency.showWay(LatencyPair(from: way.from, to: way.to)) } label: {
            HStack(spacing: theme.spacing(2)) {
                Text(verbatim: way.text).lineLimit(1).truncationMode(.middle).rokanTooltip(way.text, when: .truncated)
                    .foregroundStyle(theme.color(.text))
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let loss = way.cell.loss { Text(verbatim: loss.text).foregroundStyle(theme.color(loss.tone.color)) }
                Text(verbatim: way.cell.delay.text).foregroundStyle(theme.color(way.cell.delay.tone.color))
            }
            .font(Font(theme.font(.small))).numeric()
            .padding(.horizontal, theme.spacing(1))
            .frame(height: CGFloat(theme.metrics.h28))
            .background(MenuHighlight(active: way.chosen, fill: .selectionRow))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(way.chosen ? .isSelected : [])
        .accessibilityIdentifier("latency-way-\(way.from)")
    }
}

private struct MatrixEdge: ViewModifier {
    let shown: Bool
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        let theme = settings.theme
        content.overlay(alignment: .trailing) {
            if shown {
                HStack(spacing: 0) {
                    theme.color(.separator).frame(width: CGFloat(theme.metrics.separator))
                    LinearGradient(colors: [theme.color(.background), .clear], startPoint: .leading, endPoint: .trailing)
                        .frame(width: theme.spacing(1))
                }
                .offset(x: theme.spacing(1))
                .allowsHitTesting(false)
            }
        }
    }
}

private extension View {
    func innerRing(_ shown: Bool, theme: Theme) -> some View {
        overlay {
            Color.clear.focusRing(shown, theme: theme, radius: 0).padding(2 * CGFloat(theme.metrics.accentLine)).allowsHitTesting(false)
        }
    }

    func pinned(_ axis: SwiftUI.Axis) -> some View {
        visualEffect { content, proxy in
            let frame = proxy.frame(in: .scrollView)
            return axis == .vertical ? content.offset(y: max(0, -frame.minY)) : content.offset(x: max(0, -frame.minX))
        }
    }
}
