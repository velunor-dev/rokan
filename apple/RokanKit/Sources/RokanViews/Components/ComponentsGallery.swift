// The screenshot uses the same controls as the app. Freeze their interaction feedback without
// moving the pointer or giving a text field first responder status. Table widths are in grid units.
#if canImport(RokanMock)
import RokanCore
import RokanKit
import SwiftUI

extension EnvironmentValues {
    @Entry var forcedState: ButtonState? = nil
    @Entry var hoveredChoice: String? = nil
}

private extension View {
    func sample(forcedState: ButtonState) -> some View {
        environment(\.forcedState, forcedState)
            .disabled(forcedState == .disabled)
    }
}

public struct ComponentsGallery: View {
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }
    private var unit: CGFloat { theme.spacing(1) }
    private var column: CGFloat { CGFloat(theme.metrics.centerMinWidth) }

    @State private var path = ["/", "var", "www", "app"]

    public init() {}

    public var body: some View {
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(alignment: .top, spacing: theme.spacing(6)) {
                section(2, "ui-shot-buttons") { buttons }.frame(width: column)
                section(3, "ui-shot-controls") { controls }
            }
            section(4, "ui-shot-tabs") { tabs }
            section(5, "ui-shot-panels") { panels }
            HStack(alignment: .top, spacing: theme.spacing(3)) {
                section(6, "ui-shot-table") { table }.frame(width: column + CGFloat(theme.metrics.h40))
                section(7, "ui-shot-inputs") {
                    HStack(alignment: .top, spacing: unit) {
                        inputs
                        menu
                    }
                }
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .padding(theme.spacing(2))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(theme.color(.background))
        .environment(\.forcedState, .normal)
    }

    private func section(_ number: Int, _ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(spacing: theme.spacing(2)) {
                Text("\(number) · \(L(title))")
                    .font(Font(theme.font(.title, weight: .semibold)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityAddTraits(.isHeader)
                theme.color(.separator).frame(height: CGFloat(theme.metrics.separator))
            }
            .frame(height: CGFloat(theme.metrics.h20))
            content().allowsHitTesting(number == 7)
        }
    }

    private func caption(_ id: String) -> some View {
        Text(L(id)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
    }

    private var buttons: some View {
        let states: [ButtonState] = [.normal, .hover, .pressed, .focused, .disabled]
        let rows: [(ButtonKind, String, String)] = [
            (.primary, "ui-shot-primary", "ui-save"),
            (.secondary, "ui-shot-secondary", "ui-host-new"),
            (.text, "ui-shot-text", "ui-cancel"),
            (.danger, "ui-shot-danger", "ui-shot-delete"),
        ]
        return Grid(alignment: .leading, horizontalSpacing: 0, verticalSpacing: theme.spacing(1)) {
            GridRow {
                Color.clear.frame(width: column / 6, height: 0)
                ForEach(["ui-shot-default", "ui-shot-hover", "ui-shot-pressed", "ui-shot-focus", "ui-shot-disabled"], id: \.self) { id in
                    caption(id).frame(width: column / 6, alignment: .leading)
                }
            }
            ForEach(rows.indices, id: \.self) { i in
                let (kind, label, title) = rows[i]
                GridRow {
                    Text(L(label))
                    ForEach(states, id: \.self) { state in
                        Button {} label: {
                            HStack(spacing: unit) {
                                if kind == .secondary { symbol(.plus, small: false) }
                                Text(L(title))
                            }
                        }
                        .buttonStyle(RokanButtonStyle(kind: kind))
                        .sample(forcedState: state)
                    }
                }
            }
            GridRow {
                Text(L("ui-density-compact"))
                HStack(spacing: theme.spacing(3)) {
                    Button {} label: {
                        HStack(spacing: theme.spacing(0)) {
                            symbol(.arrowLineDown, small: true)
                            Text(L("ui-host-import"))
                        }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    Button {} label: {
                        HStack(spacing: theme.spacing(0)) {
                            symbol(.power, small: true)
                            Text(L("ui-host-action-connect"))
                        }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    Button(L("ui-files-follow")) {}.buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact, on: true))
                }
                .gridCellColumns(states.count)
            }
        }
    }

    private func symbol(_ name: Icon, small: Bool) -> some View {
        Image(icon: name)
            .glyph(CGFloat(small ? theme.metrics.iconSmall : theme.metrics.icon))
            .foregroundStyle(theme.color(.icon)).accessibilityHidden(true)
    }

    private func example(_ label: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            content()
            caption(label)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var controls: some View {
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(spacing: unit) {
                bell("ui-shot-default", .normal)
                bell("ui-shot-hover", .hover)
                bell("ui-shot-focus", .focused)
                bell("ui-shot-disabled", .disabled)
                bell("ui-shot-badge", .normal, badge: true)
            }
            HStack(spacing: unit) {
                panelToggle(.left, true, "ui-shot-open")
                panelToggle(.left, false, "ui-shot-closed")
                panelToggle(.bottom, true, "ui-panel-bottom")
                panelToggle(.right, nil, "ui-shot-absent")
                HStack(spacing: unit) {
                    more
                    more.sample(forcedState: .hover)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack(spacing: unit) {
                toggle("ui-reduce-motion-off", false)
                toggle("ui-reduce-motion-on", true)
                toggle("ui-shot-focus", true, .focused)
                toggle("ui-shot-disabled", false, .disabled)
            }
            HStack(spacing: unit) {
                checkbox("ui-shot-unchecked", [false])
                checkbox("ui-shot-checked", [true])
                checkbox("ui-shot-mixed", [true, false])
                checkbox("ui-shot-focus", [true], .focused)
                checkbox("ui-shot-disabled", [false], .disabled)
            }
        }
    }

    private func bell(_ label: String, _ state: ButtonState, badge: Bool = false) -> some View {
        example(label) {
            IconButton(symbol: .bell, label: L("ui-notifications"), badge: badge) {}
                .sample(forcedState: state)
        }
    }

    private var more: some View {
        IconButton(symbol: .dotsThree, label: L("ui-more"), size: .inline) {}
    }

    private func panelToggle(_ edge: PanelEdge, _ open: Bool?, _ label: String) -> some View {
        example(label) {
            PanelToggle(edge: edge, isOpen: open.map { .constant($0) }, label: L(label))
        }
    }

    private func toggle(_ label: String, _ on: Bool, _ state: ButtonState = .normal) -> some View {
        example(label) {
            Toggle(isOn: .constant(on)) { EmptyView() }
                .toggleStyle(RokanToggle())
                .accessibilityLabel(L(label))
                .sample(forcedState: state)
        }
    }

    private func checkbox(_ label: String, _ values: [Bool], _ state: ButtonState = .normal) -> some View {
        example(label) {
            Toggle(sources: values.map { Binding.constant($0) }, isOn: \.self) { EmptyView() }
                .toggleStyle(RokanCheckbox())
                .accessibilityLabel(L(label))
                .sample(forcedState: state)
        }
    }

    private func choice(_ id: String, _ count: String? = nil, mark: TabMark? = nil) -> Choice<String> {
        Choice(value: id, title: L(id), identifier: id, detail: count, mark: mark)
    }

    private var tabs: some View {
        HStack(alignment: .top, spacing: theme.spacing(5)) {
            VStack(alignment: .leading, spacing: unit) {
                NavTabs(choices: [
                    choice("ui-nav-overview"), choice("ui-nav-terminal", "3"), choice("ui-nav-transfers", "2"),
                    choice("ui-nav-containers"), choice("ui-nav-forwards", "2"), Choice(value: "AI", title: "AI", identifier: "AI"),
                ], selected: "ui-nav-overview") { _ in }
                .environment(\.hoveredChoice, "ui-nav-transfers")
                PanelHeader {
                    PanelTabs(choices: [
                        choice("ui-panel-files"), choice("ui-nav-transfers", "2"), choice("ui-nav-forwards", "2", mark: .alert), choice("ui-command-history"),
                    ], selected: "ui-panel-files", moreLabel: L("ui-more")) { _ in }
                    Spacer()
                    more
                    IconButton(symbol: .caretDown, label: L("ui-dock-collapse"), size: .inline) {}
                }
                .background(theme.color(.panel))
            }
            VStack(alignment: .leading, spacing: unit) {
                SegControl(labelID: "ui-panel-filter", choices: [
                    choice("ui-activity-all", "8"), choice("ui-host-status-connected", "5"),
                    choice("ui-host-status-idle", "3"), choice("ui-monitor-alert", "1"),
                ], selected: "ui-activity-all") { _ in }
                SegControl(labelID: "ui-monitor-range", choices: [
                    choice("ui-monitor-range-live"), choice("ui-monitor-range-hour"), choice("ui-monitor-range-day"),
                ], selected: "ui-monitor-range-live", size: .compact) { _ in }
            }
            SessionTabBar(tabs: [
                .init(id: "web", title: "prod-web-01", state: .alert, unread: 2),
                .init(id: "db", title: "prod-db-01", state: .ok),
                .init(id: "api", title: "test-api-01", state: .offline),
                .init(id: "local", title: L("ui-forward-node-local")),
            ], selected: "web", select: { _ in }, close: { _ in }, add: {}) { EmptyView() }
        }
    }

    private var panels: some View {
        HStack(alignment: .top, spacing: theme.spacing(3)) {
            PanelShell(title: L("ui-panel-activity")) {
                SegControl(labelID: "ui-panel-filter", choices: [choice("ui-activity-all"), choice("ui-activity-alerts-only")],
                           selected: "ui-activity-all", size: .compact) { _ in }
                more
            } content: {
                ListRow(time: "14:02", state: .alert, text: L("ui-shot-bell"), meta: L("ui-activity-view-session"))
                ListRow(time: "13:52", state: .alert, text: L("ui-shot-usage"), meta: L("ui-monitor-alert"))
                    .sample(forcedState: .hover)
                ListRow(time: "13:41", state: .ok, text: L("ui-shot-connected"), meta: L("ui-shot-key"))
                ListRow(time: "13:40", state: .ok, text: L("ui-shot-forward"), meta: L("ui-forward-node-local"))
                ListRow(time: "12:47", state: .offline, text: L("ui-shot-disconnected"), meta: L("ui-shot-server-closed"))
            }
            VStack(spacing: unit) {
                PanelShell(title: L("ui-nav-transfers"), meta: L("ui-in-progress") + " 2") {
                    more
                    IconButton(symbol: .caretDown, label: L("ui-dock-collapse"), size: .inline) {}
                } content: {
                    fillRow("backup-1128.tar.gz", "68% · 2.4 MB/s", 0.68)
                    fillRow("dump-1129.sql.gz", "31% · 1.1 MB/s", 0.31)
                    fillRow("release-2.4.1.tar.gz", "84 MB · 13:12", 0)
                }
                PanelBanner(title: L("ui-shot-disconnected"), symbol: .warning, alert: true, buttons: [
                    BannerButton(title: L("ui-retry")) {}, BannerButton(title: L("ui-shot-delete"), danger: true) {},
                ], dismiss: {})
            }
            PanelShell(title: L("ui-monitor-disks"), meta: "3") {} content: {
                fillRow("/", "61 / 100 GB", 0.61)
                fillRow("/data", "318 / 500 GB", 0.636)
                fillRow("/var/lib/docker", "35 / 48 GB", 35.0 / 48)
            }
            .frame(width: CGFloat(theme.metrics.detailWidth))
        }
    }

    private func fillRow(_ name: String, _ value: String, _ fraction: CGFloat) -> some View {
        HStack(spacing: unit) {
            Text(name)
            Spacer()
            Text(value).numeric()
        }
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h28))
        .background {
            GeometryReader { geometry in
                let radius = CGFloat(theme.metrics.radiusMark)
                UnevenRoundedRectangle(bottomTrailingRadius: radius, topTrailingRadius: radius)
                    .fill(theme.color(.chartBlue).opacity(0.10))
                    .frame(width: geometry.size.width * fraction)
                    .padding(.vertical, CGFloat(theme.metrics.accentLine))
            }
        }
    }

    private var table: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Toggle(sources: [Binding.constant(false), .constant(true)], isOn: \.self) { EmptyView() }
                    .toggleStyle(RokanCheckbox()).frame(width: CGFloat(theme.metrics.h40))
                    .accessibilityLabel(L("ui-shot-checked"))
                Text(L("ui-files-name") + " ↑").padding(.leading, theme.spacing(2)).frame(width: 22 * unit, alignment: .leading)
                Text(L("ui-editor-host")).frame(width: 22 * unit, alignment: .leading)
                Text(L("ui-shot-system")).frame(width: 14 * unit, alignment: .leading)
                Text("CPU").frame(width: 11 * unit, alignment: .leading)
                Text(L("ui-monitor-memory")).frame(width: 11 * unit, alignment: .leading)
                Text(L("ui-monitor-disks")).frame(width: 11 * unit, alignment: .leading)
                Text(L("ui-shot-latency")).frame(width: 9 * unit, alignment: .trailing)
            }
            .font(Font(theme.font(.small, weight: .medium)))
            .foregroundStyle(theme.color(.textTertiary))
            .frame(height: CGFloat(theme.metrics.h28))
            Text(L("ui-shot-production") + " 5")
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textTertiary))
                .padding(.leading, theme.spacing(2))
                .frame(maxWidth: .infinity, alignment: .leading)
                .frame(height: CGFloat(theme.metrics.h28))
                .background(theme.color(.panel))
            host("prod-web-01", "deploy@203.0.113.24", "24.04", distro: "ubuntu", fill: .hoverRow) {
                usage(23)
                usage(64)
                usage(72)
                latency("32 ms")
            }
            host("prod-db-01", "root@203.0.113.31", "12", distro: "debian", fill: .selectionRow) {
                usage(41)
                usage(78, .statusWarn)
                usage(91, .statusAlert)
                latency("34 ms")
            }
            host("test-worker-01", "deploy@192.0.2.18", "22.04", distro: "ubuntu", checked: true) { caption("ui-shot-recent") }
            host("vps-tokyo", "root@198.51.100.40", "—", focused: true) { caption("ui-host-never") }
            host("nas-home", "root@192.0.2.19", "12", distro: "debian", checked: true, focused: true) {
                caption("ui-shot-recent")
            }
        }
        .lineLimit(1)
    }

    private func host(
        _ name: String, _ address: String, _ system: String, distro: String? = nil, fill: ThemeColorName? = nil,
        checked: Bool = false, focused: Bool = false, @ViewBuilder readings: () -> some View
    ) -> some View {
        let connected = fill != nil
        return HStack(spacing: 0) {
            Toggle(isOn: .constant(checked)) { EmptyView() }
                .toggleStyle(RokanCheckbox()).frame(width: CGFloat(theme.metrics.h40))
                .accessibilityLabel(name)
            HStack(spacing: unit) {
                StatusDot(state: connected ? .ok : .offline)
                Text(name)
            }
            .padding(.leading, theme.spacing(2))
            .frame(width: 22 * unit, alignment: .leading)
            Text(address)
                .font(Font(theme.font(.mono)))
                .foregroundStyle(theme.color(fill == .selectionRow ? .textSelected : .textTertiary))
                .frame(width: 22 * unit, alignment: .leading)
            HStack(spacing: unit) {
                DistroLogo(id: distro, size: CGFloat(theme.metrics.iconSmall))
                Text(system)
            }.frame(width: 14 * unit, alignment: .leading)
            HStack(spacing: 0, content: readings)
                .frame(width: 42 * unit, alignment: .leading)
            HStack(spacing: theme.spacing(0)) {
                if connected {
                    IconButton(symbol: .terminalWindow, label: L("ui-nav-terminal"), size: .inline) {}
                    IconButton(symbol: .folder, label: L("ui-panel-files"), size: .inline) {}
                } else {
                    Button(L("ui-host-action-connect")) {}.buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                }
                more
            }
            .frame(maxWidth: .infinity, alignment: .trailing)
            .padding(.trailing, unit)
        }
        .frame(height: CGFloat(theme.metrics.h32))
        .background(theme.color(checked ? .selectionRow : fill ?? .background))
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
        .overlay {
            if focused { Rectangle().strokeBorder(theme.color(.statusInfo), lineWidth: CGFloat(theme.metrics.accentLine)) }
        }
    }

    private func usage(_ percent: Int, _ color: ThemeColorName = .data) -> some View {
        let width = CGFloat(theme.metrics.progressWidth)
        return HStack(spacing: CGFloat(theme.metrics.radius)) {
            Bar(fraction: Double(percent) / 100, color: color, height: CGFloat(theme.metrics.progressHeight))
                .frame(width: width)
            Text("\(percent)%")
                .font(Font(theme.font(.small, weight: .medium)))
                .numeric()
                .frame(width: width, alignment: .trailing)
        }
        .frame(width: 11 * unit, alignment: .leading)
    }

    private func latency(_ text: String) -> some View {
        Text(text).font(Font(theme.font(.mono))).frame(width: 9 * unit, alignment: .trailing)
    }

    private var menu: some View {
        let list = MenuList(title: L("ui-more"), entries: [
            MenuEntry(title: L("ui-search-terminal"), icon: .terminalWindow, shortcut: "⌘T") {},
            MenuEntry(title: L("ui-panel-files"), icon: .folder, shortcut: "⇧⌘F") {},
            MenuEntry(title: L("ui-host-action-copy-address"), icon: .copy) {},
            .separator,
            MenuEntry(title: L("ui-host-action-edit"), icon: .pencilSimple, shortcut: "⌘E") {},
            .separator,
            MenuEntry(title: L("ui-shot-delete") + "…", icon: .trash, danger: true) {},
        ], selected: 1, hover: { _ in }, pick: { _ in })
        return list.frame(width: list.size(theme).width, height: list.size(theme).height)
    }

    private var inputs: some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Grid(alignment: .leading, horizontalSpacing: unit, verticalSpacing: unit) {
                GridRow {
                    caption("ui-shot-default")
                    TextInput("ui-shot-default", text: .constant(""), identifier: "filter",
                              placeholder: L("ui-sidebar-filter"), showsLabel: false)
                }
                GridRow {
                    caption("ui-shot-focus")
                    TextInput("ui-shot-focus", text: .constant("prod"), identifier: "query", showsLabel: false)
                        .sample(forcedState: .focused)
                }
                GridRow(alignment: .top) {
                    caption("ui-shot-error")
                    TextInput("ui-shot-error", text: .constant("203.0.113."), identifier: "address",
                              error: L("ui-shot-invalid"), showsLabel: false)
                }
            }
            .allowsHitTesting(false)
            HStack(spacing: unit) {
                StatusDot(state: .ok)
                StatusDot(state: .warn)
                StatusDot(state: .alert)
                StatusDot(state: .offline)
                CountBadge(count: 3)
                Tag(text: "web 3")
                Tag(text: "docker 4")
                Mark(text: "SSH")
            }
            HStack(spacing: unit) {
                Text(L("ui-host-status-connected")).foregroundStyle(theme.color(.statusOk))
                Text(L("ui-shot-near")).foregroundStyle(theme.color(.statusWarn))
                Text(L("ui-shot-denied")).foregroundStyle(theme.color(.textAlert))
                Text(L("ui-host-status-idle")).foregroundStyle(theme.color(.textTertiary))
            }
            .font(Font(theme.font(.small)))
            HStack(spacing: unit) {
                Image(icon: .folder).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                ForEach(path.indices, id: \.self) { index in
                    if index > 0 { Image(icon: .caretRight).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true) }
                    Button(path[index]) { path = Array(path.prefix(index + 1)) }
                        .buttonStyle(.plain)
                        .foregroundStyle(theme.color(index == path.count - 1 ? .textEmphasis : .textSecondary))
                }
            }
            .frame(height: CGFloat(theme.metrics.h32))
        }
        .frame(width: CGFloat(theme.metrics.sidebarWidth), alignment: .leading)
    }
}
#endif
