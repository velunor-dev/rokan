// Split and move controls shared by pane headers and the toolbar. Bind the dropdown to session ID and generation
// so a stale pick cannot target a replacement. A move keeps the live session. Duplicate uses Split Right because
// a split already creates a new session on the same target.
import RokanCore
import RokanKit
import SwiftUI

@MainActor enum SplitItem: String, CaseIterable {
    case left, right, up, down
    case moveLeft = "move-left", moveRight = "move-right", moveUp = "move-up", moveDown = "move-down"
    case expand
    case newTab = "new-tab"
    case duplicate, close

    var identifier: String { "split-menu-\(rawValue)" }

    static let splits: [SplitItem] = [.left, .right, .up, .down]
    static let moves: [SplitItem] = [.moveLeft, .moveRight, .moveUp, .moveDown]
    static let rows: [SplitItem] = [.expand, .newTab, .duplicate]

    var icon: Icon {
        switch self {
        case .left, .moveLeft: .squareHalfMirror
        case .right, .moveRight: .squareHalf
        case .up, .moveUp: .squareHalfBottomFlip
        case .down, .moveDown: .squareHalfBottom
        case .expand: .arrowsOut
        case .newTab: .appWindow
        case .duplicate: .copySimple
        case .close: .x
        }
    }

    func shortcut(_ settings: SettingsStore) -> String? {
        let action: ShortcutAction? = switch self {
        case .right: .splitRight
        case .down: .splitDown
        case .moveLeft: .movePaneLeft
        case .moveRight: .movePaneRight
        case .moveUp: .movePaneUp
        case .moveDown: .movePaneDown
        case .expand: .expandPane
        case .newTab: .movePaneToNewTab
        case .close: .closePane
        case .left, .up, .duplicate: nil
        }
        return action.flatMap(settings.shortcut).map(ShortcutsSection.keyLabel)
    }

    static func choices(expanded: Bool, alone: Bool, settings: SettingsStore) -> [Choice<String>] {
        allCases.map { $0.choice(expanded: expanded, alone: alone, settings: settings) }
    }

    func choice(expanded: Bool, alone: Bool, settings: SettingsStore) -> Choice<String> {
        let title = switch self {
        case .left: "ui-split-left"
        case .right: "ui-split-right"
        case .up: "ui-split-up"
        case .down: "ui-split-down"
        case .moveLeft: "ui-pane-move-left"
        case .moveRight: "ui-pane-move-right"
        case .moveUp: "ui-pane-move-up"
        case .moveDown: "ui-pane-move-down"
        case .expand: expanded ? "ui-restore-pane" : "ui-expand-pane"
        case .newTab: "ui-pane-move-new-tab"
        case .duplicate: "ui-duplicate-split"
        case .close: "ui-close-pane"
        }
        let enabled = switch self {
        case .moveLeft, .moveRight, .moveUp, .moveDown, .newTab: !alone
        case .expand: expanded || !alone
        default: true
        }
        return Choice(value: identifier, title: L(title), identifier: identifier, enabled: enabled, detail: shortcut(settings))
    }

    static func run(_ value: String, session: String, tab: RokanCore.TabView, store: SessionsStore, window: WindowState) {
        switch allCases.first(where: { $0.identifier == value }) {
        case .left: window.split(session, axis: .horizontal, before: true, in: tab, store: store)
        case .right, .duplicate: window.split(session, axis: .horizontal, in: tab, store: store)
        case .up: window.split(session, axis: .vertical, before: true, in: tab, store: store)
        case .down: window.split(session, axis: .vertical, in: tab, store: store)
        case .moveLeft: window.movePane(session, axis: .horizontal, before: true, in: tab, store: store)
        case .moveRight: window.movePane(session, axis: .horizontal, before: false, in: tab, store: store)
        case .moveUp: window.movePane(session, axis: .vertical, before: true, in: tab, store: store)
        case .moveDown: window.movePane(session, axis: .vertical, before: false, in: tab, store: store)
        case .expand: window.toggleExpanded(session, in: tab, store: store)
        case .newTab: window.moveToNewTab(session, in: tab, store: store)
        case .close: store.closeSession(session: session)
        case nil: break
        }
    }
}

struct SplitMenu<Label: View>: View {
    let session: SessionView
    let tab: RokanCore.TabView
    let store: SessionsStore
    let identifier: String
    @ViewBuilder let label: (_ open: Bool) -> Label
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let (expanded, alone) = (window.expanded.contains(tab.id), tab.leaves.count == 1)
        let choice = { (item: SplitItem) in item.choice(expanded: expanded, alone: alone, settings: settings) }
        MenuButton(
            labelID: "ui-split", value: "", identifier: identifier,
            choices: SplitItem.choices(expanded: expanded, alone: alone, settings: settings), selected: "",
            panel: DropdownPanel { highlighted, pick in
                AnyView(SplitMenuPanel(choice: choice, highlighted: highlighted, pick: pick))
            },
            target: TerminalToolbar.target(session),
            pick: { SplitItem.run($0, session: session.id, tab: tab, store: store, window: window) },
            label: label
        )
    }
}

private struct SplitMenuPanel: View {
    let choice: (SplitItem) -> Choice<String>
    @Binding var highlighted: String?
    let pick: @MainActor (String) -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        VStack(alignment: .leading, spacing: 0) {
            tiles("ui-split-new", SplitItem.splits)
            divider
            tiles("ui-split-move", SplitItem.moves)
            divider
            ForEach(SplitItem.rows, id: \.self) { row($0, choice($0)) }
            divider
            row(.close, choice(.close))
        }
        .padding(theme.spacing(0))
        .frame(width: CGFloat(metrics.splitMenuWidth), alignment: .leading)
        .modifier(DropdownSurface())
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L("ui-split"))
    }

    private func tiles(_ heading: String, _ group: [SplitItem]) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: 0) {
            Text(L(heading))
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textTertiary))
                .padding(.horizontal, theme.spacing(1))
                .padding(.vertical, theme.spacing(0))
                .accessibilityAddTraits(.isHeader)
            HStack(spacing: 0) {
                ForEach(group, id: \.self) { tile($0, choice($0)) }
            }
            .padding(.horizontal, theme.spacing(1))
            .padding(.bottom, theme.spacing(0))
        }
    }

    private var divider: some View {
        Rectangle()
            .fill(settings.theme.color(.border))
            .frame(height: CGFloat(settings.theme.metrics.separator) / displayScale)
            .padding(.horizontal, settings.theme.spacing(1))
            .padding(.vertical, settings.theme.spacing(0))
    }

    private func tile(_ item: SplitItem, _ choice: Choice<String>) -> some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let shape = RoundedRectangle(cornerRadius: CGFloat(metrics.radiusPanel))
        let lit = highlighted == choice.value
        return Button { pick(choice.value) } label: {
            Image(icon: item.icon).glyph(CGFloat(metrics.icon))
                .foregroundStyle(theme.color(choice.enabled ? .text : .textTertiary))
                .frame(width: CGFloat(metrics.splitTileWidth), height: CGFloat(metrics.h28))
                .background(MenuHighlight(active: lit))
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .disabled(!choice.enabled)
        .onHover { if $0, choice.enabled { highlighted = choice.value } }
        .rokanTooltip([choice.title, choice.detail].compactMap(\.self).joined(separator: " "), when: .truncated)
        .accessibilityLabel(choice.title)
        .accessibilityIdentifier(choice.identifier)
    }

    private func row(_ item: SplitItem, _ choice: Choice<String>) -> some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let color: ThemeColorName = !choice.enabled ? .textTertiary : .textEmphasis
        return Button { pick(choice.value) } label: {
            HStack(spacing: theme.spacing(2)) {
                Image(icon: item.icon).glyph(CGFloat(metrics.icon)).accessibilityHidden(true)
                Text(choice.title)
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if let detail = choice.detail {
                    Text(detail)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                }
            }
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(color))
            .padding(.horizontal, theme.spacing(3) - theme.spacing(1))
            .frame(height: CGFloat(metrics.h28))
            .background(MenuHighlight(active: highlighted == choice.value))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!choice.enabled)
        .onHover { if $0, choice.enabled { highlighted = choice.value } }
        .accessibilityIdentifier(choice.identifier)
    }
}
