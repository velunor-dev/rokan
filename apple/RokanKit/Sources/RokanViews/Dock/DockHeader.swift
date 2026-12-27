// Dock tabs and panel moves. Use DockArea's coordinate space and the release event's location for drops.
// Only release a drag still owned by this panel and page, including on gesture cancellation or disappearance.
// Move keyboard focus by panel ID after a non-drag move. A panel without a tab needs the same move controls
// through DockMover, including keyboard and VoiceOver actions.
// Tabs that do not all fit with their titles turn into icons; the selected one keeps its title while there is room.
// shortcut: tabs that do not fit even as icons are clipped, add an overflow menu when a dock can hold more panels than fit
import RokanCore
import RokanKit
import SwiftUI

private struct MonitorRange: View {
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        @Bindable var monitor = monitor
        LiveMonitor.range(settings.theme, $monitor.tier)
    }
}

struct DockTabFrames: PreferenceKey {
    static let defaultValue: [String: CGRect] = [:]

    static func reduce(value: inout [String: CGRect], nextValue: () -> [String: CGRect]) {
        value.merge(nextValue()) { _, frame in frame }
    }
}

struct DockHeader: View {
    let model: DockModel
    let dock: Dock
    let collapsed: Bool
    let maximized: Bool
    let area: CGSize
    let centerMin: CGSize
    let auto: Set<Dock>
    let focus: FocusState<String?>.Binding
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            PanelHeader {
                strip
                if dock == .bottom && collapsed {
                    HStack(spacing: theme.spacing(2)) {
                        if let brief = model.active(in: .bottom)?.brief {
                            brief()
                        } else {
                            let files = model.panels(in: .bottom).first { $0.id == "files" }
                            let summary = files?.summary ?? model.active(in: .bottom)?.summary ?? ""
                            if files != nil { Rule(height: theme.spacing(3)) }
                            Text(summary)
                                .rokanTooltip(summary, when: .truncated)
                                .font(Font(theme.font(.body)))
                                .foregroundStyle(theme.color(.textTertiary))
                                .lineLimit(1)
                                .truncationMode(.tail)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier("dock-bottom-summary")
                } else {
                    Spacer(minLength: 0)
                }
                if !collapsed, model.active(in: dock)?.id == "monitor" {
                    MonitorRange()
                    RokanMenu {
                        MenuEntry(title: L("ui-widgets-edit"), icon: .pencilSimple) { model.window.editingWidgets = true }
                    } label: {
                        Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall)).frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
                    }
                    .fixedSize()
                    .accessibilityLabel(L("ui-more")).accessibilityIdentifier("monitor-more")
                }
                controls
            }
            .contentShape(Rectangle())
            .onTapGesture {
                if dock == .bottom && collapsed { model.toggleFromControl(.bottom) }
            }
            if !collapsed, let accessory = model.active(in: dock)?.accessory {
                accessory()
                    .padding(.horizontal, theme.spacing(1))
                    .frame(minHeight: CGFloat(theme.metrics.h36))
                    .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            }
        }
    }

    private var strip: some View {
        ViewThatFits(in: .horizontal) {
            row(.all)
            row(.selected)
            row(.none)
        }
        .frame(minWidth: 0, alignment: .leading)
        .clipped()
        .layoutPriority(1)
    }

    private enum Titles { case all, selected, none }

    private func row(_ titles: Titles) -> some View {
        HStack(spacing: settings.theme.spacing(titles == .all ? 3 : 1)) { tabs(titles) }
            .slidingSelection(model.active(in: dock)?.id)
    }

    private var controls: DockControls {
        DockControls(model: model, dock: dock, collapsed: collapsed, maximized: maximized)
    }

    private func tabs(_ titles: Titles) -> some View {
        let active = model.active(in: dock)?.id
        let panels = model.panels(in: dock)
        return ForEach(panels) { panel in
            Group {
                if collapsed && panel.id == "overview-bottom" && panel.id == active {
                    Button { model.toggleFromControl(dock) } label: {
                        Label(L("ui-panel-activity"), icon: .caretRight)
                            .font(Font(settings.theme.font(.body, weight: .semibold)))
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(String(panel.count))
                } else {
                    PanelTab(title: panel.title, icon: titles == .all ? nil : panel.icon,
                             titled: titles == .all || titles == .selected && panel.id == active,
                             count: panel.count > 0 ? String(panel.count) : nil, selected: panel.id == active) {
                        Task { await model.select(panel.id) }
                    }
                }
            }
            .accessibilityIdentifier("dock-tab-\(panel.id)")
            .background {
                GeometryReader { proxy in
                    Color.clear.preference(key: DockTabFrames.self, value: [panel.id: proxy.frame(in: .named("dock-area"))])
                }
            }
            .focusable(interactions: .activate)
            .modifier(
                DockMoves(
                    mover: DockMover(model: model, dock: dock, panel: panel.id, area: area, centerMin: centerMin, auto: auto, focus: focus)
                )
            )
        }
    }
}

struct DockMover {
    let model: DockModel
    let dock: Dock
    let panel: String
    let area: CGSize
    let centerMin: CGSize
    let auto: Set<Dock>
    let focus: FocusState<String?>.Binding
}

private struct DockMoves: ViewModifier {
    let mover: DockMover
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @GestureState private var dragging = false

    func body(content: Content) -> some View {
        let (model, panel) = (mover.model, mover.panel)
        let others = [Dock.leading, .bottom, .trailing].filter { $0 != mover.dock }
        content
            .focused(mover.focus, equals: panel)
            .simultaneousGesture(drag)
            .onChange(of: dragging) { _, own in
                if !own { model.release(panel) }
            }
            .onDisappear {
                if window.dockDrag?.panel == panel { window.dockDrag = nil }
            }
            .rokanContextMenu(model.panels(in: mover.dock).first { $0.id == panel }?.title ?? L("ui-more")) {
                if model.panels(in: mover.dock).count > 1 {
                    for offset in [-1, 1] { reorder(offset) }
                    MenuEntry.separator
                }
                for target in others {
                    MenuEntry(title: Self.label(target), icon: Self.icon(target), identifier: "dock-move-\(target)") { move(to: target) }
                }
            }
            .accessibilityActions { reorderButtons }
            .accessibilityAction(named: Text(Self.label(others[0]))) { move(to: others[0]) }
            .accessibilityAction(named: Text(Self.label(others[1]))) { move(to: others[1]) }
            .onKeyPress(keys: [.leftArrow, .downArrow, .rightArrow]) { press in
                guard press.modifiers.intersection([.command, .option, .control, .shift]) == [.command, .option] else { return .ignored }
                let target: Dock = switch press.key {
                case .leftArrow: .leading
                case .downArrow: .bottom
                default: .trailing
                }
                guard target != mover.dock else { return .ignored }
                move(to: target)
                return .handled
            }
    }

    @ViewBuilder private var reorderButtons: some View {
        ForEach([-1, 1], id: \.self) { offset in
            let item = reorder(offset)
            Button(item.title, action: item.action).disabled(!item.enabled)
        }
    }

    private func reorder(_ offset: Int) -> MenuEntry {
        let target = mover.model.neighbor(mover.panel, in: mover.dock, by: offset)
        return MenuEntry(title: L(offset < 0 ? "ui-move-left" : "ui-move-right"), icon: offset < 0 ? .arrowLeft : .arrowRight, enabled: target != nil) {
            guard let target else { return }
            Task {
                await mover.model.reorder(mover.panel, to: target, in: mover.dock)
                mover.focus.wrappedValue = mover.panel
            }
        }
    }

    private var drag: some Gesture {
        let mover = mover
        return DragGesture(minimumDistance: settings.theme.spacing(2), coordinateSpace: .named("dock-area"))
            .updating($dragging) { value, dragging, _ in
                mover.model.drag(mover.panel, to: value.location, starting: !dragging)
                dragging = true
            }
            .onEnded { value in
                guard mover.model.release(mover.panel) else { return }
                let release = DockDrag(page: mover.model.page, panel: mover.panel, location: value.location)
                Task { await mover.model.drop(release, in: mover.area, centerMin: mover.centerMin, auto: mover.auto) }
            }
    }

    private func move(to target: Dock) {
        let mover = mover
        Task {
            await mover.model.move(mover.panel, to: target)
            mover.focus.wrappedValue = mover.panel
        }
    }

    private static func label(_ dock: Dock) -> String {
        switch dock {
        case .leading: L("ui-dock-move-leading")
        case .bottom: L("ui-dock-move-bottom")
        case .trailing: L("ui-dock-move-trailing")
        }
    }

    private static func icon(_ dock: Dock) -> Icon {
        switch dock {
        case .leading: .sidebar
        case .bottom: .squareHalfBottom
        case .trailing: .sidebarMirror
        }
    }
}

private struct DockMovable: ViewModifier {
    @Environment(\.dockMover) private var mover

    func body(content: Content) -> some View {
        if let mover {
            content.modifier(DockMoves(mover: mover))
        } else {
            content
        }
    }
}

extension View {
    func dockMoves() -> some View { modifier(DockMovable()) }
}

struct DockControls: View {
    let model: DockModel
    let dock: Dock
    let collapsed: Bool
    let maximized: Bool
    @Environment(SettingsStore.self) private var settings

    static func hint(_ label: String, _ dock: Dock, _ settings: SettingsStore) -> String {
        let action: ShortcutAction = switch dock {
        case .leading: .toggleSidebar
        case .bottom: .toggleBottomPanel
        case .trailing: .toggleRightPanel
        }
        let keys = settings.shortcut(action).map(ShortcutsSection.keyLabel) ?? ""
        return keys.isEmpty ? label : "\(label)  \(keys)"
    }

    var body: some View {
        let row = CGFloat(settings.theme.metrics.h32)
        let icon: Icon = switch dock {
        case .leading: .sidebar
        case .bottom: collapsed ? .caretUp : .caretDown
        case .trailing: .sidebarMirror
        }
        HStack(spacing: settings.theme.spacing(1)) {
            if dock == .bottom && !collapsed {
                IconButton(
                    icon: maximized ? .arrowsIn : .arrowsOut,
                    labelID: maximized ? "ui-dock-restore" : "ui-dock-maximize", identifier: "dock-bottom-maximize"
                ) {
                    model.toggleMaximized()
                }
                .focusable(interactions: .activate)
                .frame(width: row, height: row)
            }
            IconButton(icon: icon, labelID: collapsed ? "ui-dock-expand" : "ui-dock-collapse", identifier: "dock-\(dock)-collapse") {
                model.toggleFromControl(dock)
            }
            .rokanTooltip(Self.hint(L(collapsed ? "ui-dock-expand" : "ui-dock-collapse"), dock, settings))
            .focusable(interactions: .activate)
            .dockMoves()
            .frame(width: row, height: row)
        }
    }
}

extension EnvironmentValues {
    @Entry var dockControls: AnyView? = nil
    @Entry var dockMover: DockMover? = nil
}
