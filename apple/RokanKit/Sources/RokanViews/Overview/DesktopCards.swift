// The cards of the Windows hosts above the table of the others. All cards are of one size, so the grid knows which rows
// are in sight without asking its lazy children, whose onAppear comes early. The core only fetches the pictures of those
// cards. Every mounted view names its cards under an owner of its own, so one that leaves late takes none from the next.
//
// The cards give way to the table until it is whole or has its share of the height. Choosing one resizes none: their
// width is the smaller of the two that fill the page without and with the inspector, which only takes columns.
// shortcut: two scroll areas, merge them if people miss one long page
//
// The grid is one stop of the keyboard, and the buttons of the current card follow it. The current card is the chosen
// one, or the first. The keyboard chooses it as it enters, so the ring, the inspector and the keys are at the same host.
// A click beside the cards chooses none, then an arrow chooses the first.
import RokanCore
import RokanKit
import SwiftUI

struct DesktopGrid: Equatable {
    let columns: Int
    let count: Int
    let card: CGSize
    let picture: CGFloat
    let gap: CGFloat
    let margin: CGFloat
    let top: CGFloat
    let heading: CGFloat

    init(width: CGFloat, full: CGFloat = 0, count: Int, metrics: Bool, theme: Theme) {
        self.count = count
        (gap, margin, top, heading) = (theme.spacing(2), theme.spacing(3), theme.spacing(0), CGFloat(theme.metrics.h32))
        let room = max(width - 2 * margin, 0)
        let least = 272 * CGFloat(theme.metrics.scale) - gap
        let fill = { [gap] (width: CGFloat) in
            let count = max(((width + gap) / (least + gap)).rounded(.down), 1)
            return ((width - (count - 1) * gap) / count).rounded(.down)
        }
        let whole = max(full - 2 * margin, room)
        let beside = whole - CGFloat(theme.metrics.detailWidth)
        let side = min(beside < least ? fill(whole) : min(fill(whole), fill(beside)), room)
        columns = max(Int((room + gap) / (side + gap)), 1)
        picture = (side * 9 / 16).rounded(.down)
        let lines = CGFloat(theme.metrics.h20 + theme.metrics.accentLine) + theme.spacing(3)
        card = CGSize(
            width: side,
            height: picture + theme.spacing(1) + lines + (metrics ? theme.spacing(1) + CGFloat(theme.metrics.h24) : 0) + theme.spacing(2)
        )
    }

    var content: CGFloat {
        let rows = CGFloat((count + columns - 1) / columns)
        return top + rows * card.height + max(rows - 1, 0) * gap + margin
    }

    func height(room: CGFloat, table: CGFloat) -> CGFloat {
        max(min(content, room - heading - min(table, room * 0.45)), 0)
    }

    func rows(in rect: CGRect) -> Range<Int> {
        let pitch = card.height + gap
        let first = max(Int(((rect.minY - top + gap) / pitch).rounded(.down)), 0)
        return first..<max(Int(((rect.maxY - top) / pitch).rounded(.up)), first)
    }

    func step(from index: Int, _ direction: MoveCommandDirection) -> Int {
        switch direction {
        case .left: max(index - 1, 0)
        case .right: min(index + 1, count - 1)
        case .up: index < columns ? index : index - columns
        case .down: index / columns == (count - 1) / columns ? index : min(index + columns, count - 1)
        @unknown default: index
        }
    }
}

enum DesktopStop: Hashable {
    case grid, button(host: String, String)

    var host: String? { if case .button(let host, _) = self { host } else { nil } }
}

struct Blank: View {
    let click: () -> Void

    var body: some View {
        Color.clear.contentShape(Rectangle()).onTapGesture(perform: click).accessibilityHidden(true)
    }
}

struct DesktopCards: View {
    private struct Shown: Equatable {
        let hosts: [String]
        let side: Int
    }

    private nonisolated static let space = "desktop-cards"
    static let reads = UsageColumn.bars.union(["os", "latency"])

    let actions: HostActions
    let columns: [String]
    let grid: DesktopGrid
    let height: CGFloat
    @Binding var columnsAt: CGPoint?
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale
    @State private var owner = "overview:" + UUID().uuidString
    @State private var sight = 0..<0
    @State private var menu: String?
    @FocusState private var focus: DesktopStop?

    var body: some View {
        let rows = hosts.desktops()
        let open = !hosts.snapshot.desktopsCollapsed
        VStack(spacing: 0) {
            heading(rows.count, open: open)
            Expansion(open: open) { cards(rows).frame(height: height) }
        }
        .onChange(of: shown(rows, open: open), initial: true) { _, shown in
            if shown.hosts.isEmpty { app.desktops.hide(by: owner) } else { app.desktops.show(shown.hosts, side: shown.side, by: owner) }
        }
        .onDisappear { app.desktops.hide(by: owner) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("desktops")
    }

    private func shown(_ rows: [HostRow], open: Bool) -> Shown {
        let seen = open && window.visible ? rows.dropFirst(sight.lowerBound * grid.columns).prefix(sight.count * grid.columns) : []
        return Shown(hosts: seen.map(\.id), side: Int((grid.card.width * displayScale).rounded(.up)))
    }

    private func heading(_ count: Int, open: Bool) -> some View {
        let theme = settings.theme
        return Button { hosts.toggleDesktops() } label: {
            HStack(spacing: theme.spacing(1)) {
                DisclosureCaret(open: open, size: CGFloat(theme.metrics.iconSmall))
                Text(L("desktop-section")).foregroundStyle(theme.color(.textSecondary))
                Text(verbatim: "\(count)").numeric().foregroundStyle(theme.color(.textTertiary))
                Spacer(minLength: 0)
            }
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.textSecondary))
            .padding(.horizontal, grid.margin)
            .frame(height: grid.heading)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opensColumns(at: $columnsAt)
        .onMoveCommand { direction in
            if direction == .left && open || direction == .right && !open { hosts.toggleDesktops() }
        }
        .accessibilityLabel(L(open ? "ui-panel-expanded" : "ui-panel-collapsed", ["edge": "\(L("desktop-section")) \(count)"]))
        .accessibilityAddTraits(.isHeader)
        .accessibilityIdentifier("desktops-heading")
    }

    private func cards(_ rows: [HostRow]) -> some View {
        let chosen = rows.first { $0.id == hosts.selected?.id }
        let current = rows.first { $0.id == focus?.host } ?? chosen ?? rows.first
        let focused = focus == .grid ? chosen : nil
        return ScrollViewReader { proxy in
            ScrollView {
                LazyVGrid(columns: Array(repeating: GridItem(.fixed(grid.card.width), spacing: grid.gap), count: grid.columns), alignment: .leading, spacing: grid.gap) {
                    ForEach(rows, id: \.id) { row in
                        card(row, current: row.id == current?.id).frame(height: grid.card.height)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(EdgeInsets(top: grid.top, leading: grid.margin, bottom: grid.margin, trailing: grid.margin))
                .background { Blank(click: actions.chooseNone) }
                .onGeometryChange(for: Range<Int>.self) { [grid] in grid.rows(in: $0.bounds(of: .named(Self.space)) ?? .zero) } action: { sight = $0 }
                .overlayScrollers()
            }
            .coordinateSpace(.named(Self.space))
            .scrollBounceBehavior(.basedOnSize)
            .background { Color.clear.focusable(interactions: .edit).focused($focus, equals: .grid).focusEffectDisabled() }
            .onChange(of: focus) { _, focus in
                if FocusVisible.shared.shown, focus == .grid, chosen == nil, let current { move(to: current, proxy) }
            }
            .onMoveCommand { direction in
                guard focus == .grid, let current else { return }
                let index = rows.firstIndex { $0.id == chosen?.id }
                move(to: index.map { rows[grid.step(from: $0, direction)] } ?? current, proxy)
            }
            .onKeyPress(keys: [.home, .end], phases: .down) { key in
                guard focus == .grid, let row = key.key == .home ? rows.first : rows.last else { return .ignored }
                move(to: row, proxy)
                return .handled
            }
            .onKeyPress(keys: [.return], phases: .down) { _ in
                guard let focused else { return .ignored }
                open(focused)
                return .handled
            }
            .onDeleteCommand(perform: focused.map { row in { Task { await actions.delete([row]) } } })
            .onCommand(#selector(NSText.copy(_:)), perform: focused.map { row in { actions.copyAddress(row.id) } })
            .onMenuKey {
                guard let focused else { return false }
                menu = focused.id
                return true
            }
        }
    }

    private func move(to row: HostRow, _ proxy: ScrollViewProxy) {
        actions.select(desktop: row)
        proxy.scrollTo(row.id)
    }

    private func open(_ row: HostRow) {
        Task { await actions.terminal(row.id) }
    }

    private func card(_ row: HostRow, current: Bool) -> some View {
        DesktopCardView(
            row: row, usage: monitor.usage[row.id], columns: columns, grid: grid, selected: row.id == hosts.selected?.id, current: current,
            ring: current && focus == .grid, focus: $focus, actions: actions
        ) {
            focus = .grid
            actions.select(desktop: row)
        } open: { if let chosen = hosts.selected { open(chosen) } }
            .rokanContextMenu(row.name) { actions.desktopEntries(row) }
            .rokanMenu(row.name, isPresented: Binding { menu == row.id } set: { if !$0 { menu = nil } }, cancel: { focus = .grid }) {
                actions.desktopEntries(row)
            }
    }
}
