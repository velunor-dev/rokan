// Window navigation and layout controls. Keep dock slots stable even when unavailable. TopBarLayout expects
// navigation, search and trailing controls in that order. Centre search on the window within the remaining gap.
// When space runs out the local terminal button loses its title first, then the update button, then pages overflow.
// Counting activations draws the bar again whenever a window becomes active, which is when an update hidden for its three
// days is looked at again.
import RokanCore
import RokanKit
import SwiftUI

struct TopBar: View {
    let model: AppModel
    let registry: ShortcutRegistry
    let sessions: SessionsStore
    let dock: DockModel?
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(ForwardsStore.self) private var forwards
    @Environment(TransfersStore.self) private var transfers
    @Environment(ActivityStore.self) private var activity
    @Environment(CostsStore.self) private var costs
    @Environment(PluginsStore.self) private var plugins
    @Environment(\.updates) private var updates
    @State private var activations = 0
    @ControlMotion private var motion

    static func pages(tabs: Int, forwards: UInt32, costs: UInt32) -> [Choice<AppPage>] {
        [
            Choice(value: .overview, title: L("ui-nav-overview"), identifier: "nav-overview"),
            Choice(value: .terminal, title: L("ui-nav-terminal"), identifier: "nav-terminal", detail: tabs > 0 ? "\(tabs)" : nil),
            Choice(value: .containers, title: L("ui-nav-containers"), identifier: "nav-containers"),
            Choice(value: .manage, title: L("ui-nav-manage"), identifier: "nav-manage"),
            Choice(
                value: .forwards, title: L("ui-nav-forwards"), identifier: "nav-forwards",
                detail: forwards > 0 ? "\(forwards)" : nil,
                spoken: forwards > 0 ? labelCount(id: "ui-forwards-running-count", n: forwards) : nil
            ),
            Choice(
                value: .costs, title: L("ui-nav-costs"), identifier: "nav-costs",
                detail: costs > 0 ? "\(costs)" : nil,
                spoken: costs > 0 ? labelCount(id: "ui-costs-todo-count", n: costs) : nil
            ),
        ]
    }

    private func more(_ pages: ArraySlice<Choice<AppPage>>) -> some View {
        let theme = settings.theme
        let selected = pages.first { $0.value == model.page }
        let choices = pages.map {
            Choice(value: $0.identifier, title: $0.title, identifier: $0.identifier, detail: $0.detail, spoken: $0.spoken ?? $0.detail)
        }
        return MenuButton(
            labelID: "ui-nav-more", value: selected?.title ?? "", identifier: "nav-more",
            choices: choices, selected: selected?.identifier ?? "", pick: { id in
                if let page = pages.first(where: { $0.identifier == id }) { model.navigate(to: page.value) }
            }
        ) { open in
            Image(icon: .dotsThree)
                .glyph(CGFloat(theme.metrics.icon))
                .foregroundStyle(theme.color(selected == nil ? .textSecondary : .textEmphasis))
                .frame(width: CGFloat(theme.metrics.h32), height: CGFloat(theme.metrics.h32))
                .background {
                    let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                    let block = shape.fill(theme.color(.selectionNav)).raised(.selected, radius: CGFloat(theme.metrics.radius))
                    if selected != nil {
                        block.selectionShape()
                    } else if open {
                        block
                    }
                }
                .contentShape(Rectangle())
        }
        .accessibilityAddTraits(selected == nil ? [] : .isSelected)
        .rokanTooltip(L("ui-nav-more"))
    }

    private func localTerminal(titled: Bool) -> some View {
        let theme = settings.theme
        return Button {
            registry.perform(.newLocalTerminal)
        } label: {
            HStack(spacing: theme.spacing(1)) {
                Image(icon: .terminalWindow).glyph(CGFloat(theme.metrics.icon))
                    .foregroundStyle(theme.color(.icon))
                    .accessibilityHidden(true)
                if titled { Text(L("ui-local-terminal")) }
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .accessibilityLabel(L("ui-local-terminal"))
        .rokanTooltip(L("ui-tip-local-terminal"))
        .accessibilityIdentifier("topbar-local-terminal")
    }

    private func actions(_ update: RokanCore.UpdateButton?, titled: Bool, local: Bool) -> some View {
        HStack(spacing: settings.theme.spacing(1)) {
            if let update, let updates {
                UpdatePill(update: update, titled: titled, press: UpdateButton(updates: updates).press) {
                    Task { [settings, window] in
                        do {
                            try await settings.hideUpdate(update.version)
                            window.toasts.show(L("ui-update-hidden"))
                        } catch {
                            window.toasts.show(error.message, failed: true)
                        }
                    }
                }
                .transition(.opacity)
            }
            localTerminal(titled: local)
        }
        .fixedSize()
    }

    private func toggle(_ side: Dock, _ edge: PanelEdge, _ label: String) -> some View {
        let binding: Binding<Bool>?
        if let dock, window.liveDocks[dock.page]?.contains(side) == true {
            let open = !dock.collapsed(side, auto: window.dockAuto[dock.page] ?? [])
            binding = Binding { open } set: { _ in dock.toggleFromControl(side) }
        } else if side == .leading && model.page == .settings {
            binding = Binding { window.showsSettingsSidebar(settings) } set: { window.setSettingsSidebar($0, settings: settings) }
        } else {
            binding = nil
        }
        return PanelToggle(edge: edge, isOpen: binding, label: DockControls.hint(L(label), side, settings))
            .accessibilityIdentifier("layout-toggle-\(side)")
    }

    var body: some View {
        @Bindable var window = window
        let theme = settings.theme
        let metrics = theme.metrics
        let choices = Self.pages(tabs: sessions.snapshot.tabs.count, forwards: forwards.snapshot.running, costs: costs.snapshot.todo)
        let popover = CGSize(width: CGFloat(metrics.sheetWidth) * 0.6, height: CGFloat(metrics.bottomHeight) * 1.5)
        let _ = activations
        let update = updates?.button(hidden: settings.snapshot.updateHidden)
        TopBarLayout(
            leading: window.leadingInset, trailing: CGFloat(metrics.radius), margin: theme.spacing(2),
            search: CGFloat(metrics.searchMaxWidth)
        ) {
            ViewThatFits(in: .horizontal) {
                NavTabs(choices: choices, selected: model.page) { model.navigate(to: $0) }
                    .slidingSelection(model.page)
                    .fixedSize()
                ForEach((0..<choices.count).reversed(), id: \.self) { count in
                    HStack(spacing: theme.spacing(0)) {
                        if count > 0 {
                            NavTabs(choices: Array(choices.prefix(count)), selected: model.page) { model.navigate(to: $0) }
                        }
                        if count < choices.count { more(choices.dropFirst(count)) }
                    }
                    .slidingSelection(model.page)
                    .fixedSize()
                }
            }
            GlobalSearchField()
            HStack(spacing: theme.spacing(1)) {
                if let error = window.layoutStatus.error {
                    Image(icon: .warningFill).glyph(CGFloat(theme.metrics.iconSmall))
                        .foregroundStyle(theme.color(.statusAlert))
                        .rokanTooltip(error)
                        .accessibilityLabel(error)
                        .accessibilityIdentifier("layout-error")
                }
                ViewThatFits(in: .horizontal) {
                    actions(update, titled: true, local: true)
                    actions(update, titled: true, local: false)
                    actions(update, titled: false, local: false)
                }
                HStack(spacing: CGFloat(metrics.accentLine)) {
                    toggle(.leading, .left, "ui-action-toggle-sidebar")
                    toggle(.bottom, .bottom, "ui-action-toggle-bottom-panel")
                    toggle(.trailing, .right, "ui-action-toggle-right-panel")
                }
                theme.color(.separator)
                    .frame(width: CGFloat(metrics.separator), height: CGFloat(metrics.icon))
                    .padding(.horizontal, CGFloat(metrics.radius))
                let running = transfers.snapshot.running
                IconButton(
                    symbol: .arrowsDownUp, label: L("ui-nav-transfers"), action: { window.transfersList.toggle() },
                    identifier: "nav-transfers", selected: window.transfersList || model.page == .transfers
                )
                .accessibilityValue(running > 0 ? labelCount(id: "ui-transfers-running-count", n: running) : "")
                .overlay(alignment: .topTrailing) {
                    if running > 0 { NavBadge(count: "\(running)", selected: model.page == .transfers) }
                }
                .rokanPopover(isPresented: $window.transfersList) {
                    TransfersColumn { id in
                        window.transfersList = false
                        if let id { transfers.reveal(id) }
                        model.navigate(to: .transfers)
                    }
                    .frame(width: popover.width, height: popover.height)
                }
                IconButton(
                    symbol: .sparkle, label: L("ui-nav-ai"), help: L("ui-ai-open"), action: { model.navigate(to: .ai) },
                    identifier: "nav-ai", selected: model.page == .ai
                )
                let outdated = plugins.snapshot.counts.updates
                IconButton(
                    symbol: .puzzle, label: L("ui-nav-plugins"), badge: outdated > 0, action: { model.navigate(to: .plugins) },
                    identifier: "nav-plugins", selected: model.page == .plugins
                )
                .accessibilityValue(outdated > 0 ? labelCount(id: "ui-plugins-updates-count", n: outdated) : "")
                let unread = activity.snapshot.unreadAlerts
                IconButton(
                    symbol: .bell, label: L("ui-notifications"), badge: unread > 0, animateIcon: true,
                    action: { window.notifications.toggle() }, identifier: "topbar-notifications", selected: window.notifications
                )
                .accessibilityValue(unread > 0 ? labelCount(id: "ui-notifications-unread", n: unread) : "")
                .rokanPopover(isPresented: $window.notifications) {
                    ActivityPanel { window.notifications }
                        .frame(width: popover.width, height: popover.height)
                }
                IconButton(
                    symbol: .gear, label: L("ui-nav-settings"), animateIcon: true, action: { registry.perform(.settings) },
                    identifier: "nav-settings", selected: model.page == .settings
                )
            }
        }
        .animation(update == nil ? motion.exit(motion.tokens.disappear) : motion.enter(motion.tokens.appearTransform), value: update == nil)
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didBecomeKeyNotification)) { _ in activations += 1 }
        .frame(height: CGFloat(metrics.h44))
        .background(theme.color(.toolbar))
        .overlay(alignment: .bottom) { theme.color(.separator).frame(height: CGFloat(metrics.separator)) }
    }
}

struct TopBarLayout: Layout {
    let leading: CGFloat
    let trailing: CGFloat
    let margin: CGFloat
    let search: CGFloat

    static func search(
        width: CGFloat, preferred: CGFloat, after start: CGFloat, before end: CGFloat, margin: CGFloat
    ) -> ClosedRange<CGFloat> {
        let (low, high) = (start + margin, max(start + margin, end - margin))
        let size = min(preferred, high - low)
        let x = min(max(width / 2 - size / 2, low), high - size)
        return x...(x + size)
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        proposal.replacingUnspecifiedDimensions()
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let (nav, field, items) = (subviews[0], subviews[1], subviews[2])
        let full = (nav: nav.sizeThatFits(.unspecified), items: items.sizeThatFits(.unspecified))
        let start = bounds.minX + leading
        let room = max(0, bounds.maxX - trailing - start - full.nav.width - margin * 2 - search * 0.4)
        let itemsSize = full.items.width <= room ? full.items : items.sizeThatFits(ProposedViewSize(width: room, height: bounds.height))
        let end = bounds.maxX - trailing - itemsSize.width
        let budget = max(0, end - start - margin * 2 - search * 0.4)
        let navSize = full.nav.width <= budget ? full.nav : nav.sizeThatFits(ProposedViewSize(width: budget, height: bounds.height))
        nav.place(at: CGPoint(x: start, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(navSize))
        items.place(at: CGPoint(x: end, y: bounds.midY), anchor: .leading, proposal: ProposedViewSize(itemsSize))
        let box = Self.search(
            width: bounds.width, preferred: search, after: start - bounds.minX + navSize.width, before: end - bounds.minX,
            margin: margin
        )
        field.place(
            at: CGPoint(x: bounds.minX + box.lowerBound, y: bounds.midY), anchor: .leading,
            proposal: ProposedViewSize(width: box.upperBound - box.lowerBound, height: nil)
        )
    }
}

struct NavItem: View {
    let title: String
    let identifier: String
    let selected: Bool
    var icon: Icon?
    var selectedFill = ThemeColorName.selectionNav
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        Button(action: action) {
            HStack(spacing: theme.spacing(1)) {
                if let icon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                }
                if !title.isEmpty {
                    Text(title)
                }
            }
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(selected ? .textEmphasis : .textSecondary))
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h32))
            .contentShape(Rectangle())
        }
        .buttonStyle(NavStyle(theme: theme, selected: selected, hovering: hovering, selectedFill: selectedFill))
        .onHover { hovering = $0 }
        .accessibilityIdentifier(identifier)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct NavStyle: ButtonStyle {
    let theme: Theme
    let selected: Bool
    let hovering: Bool
    @ControlMotion private var motion
    @Environment(\.selectionLabelAnimation) private var labelAnimation
    var selectedFill = ThemeColorName.selectionNav

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .animation(labelAnimation, value: selected)
            .background {
                let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                if selected {
                    shape.fill(theme.color(configuration.isPressed ? .hoverButton : selectedFill))
                        .raised(.selected, radius: CGFloat(theme.metrics.radius))
                        .selectionShape()
                } else {
                    shape.fill(configuration.isPressed ? theme.color(.hoverButton) : hovering ? theme.color(.hoverRow) : .clear)
                }
            }
            .animation(motion.hover, value: configuration.isPressed)
            .animation(motion.hover, value: hovering)
    }
}
