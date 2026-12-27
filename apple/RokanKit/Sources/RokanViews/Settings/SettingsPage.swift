// In-window settings navigation and search. Keep category and row save state in WindowState so pending work and
// failures survive navigation. Search destinations must match section anchors. Keys owns its own scrolling and
// detail layout.
import AppKit
import RokanKit
import SwiftUI

public struct SettingsPage: View {
    public enum Category: CaseIterable, Sendable {
        case general, appearance, terminal, monitor, costs, menuBar, security, keys, ai, shortcuts, quickCommands, backup, account, about

        var titleID: String {
            switch self {
            case .general: "ui-settings-general"
            case .appearance: "ui-settings-appearance"
            case .terminal: "ui-settings-terminal"
            case .monitor: "ui-settings-monitor"
            case .costs: "ui-settings-costs"
            case .menuBar: "ui-settings-menubar"
            case .security: "ui-settings-security"
            case .keys: "ui-settings-keys"
            case .ai: "ui-ai-settings"
            case .shortcuts: "ui-settings-shortcuts"
            case .quickCommands: "ui-quick"
            case .backup: "ui-settings-import-backup"
            case .account: "ui-cloud-account"
            case .about: "ui-settings-about"
            }
        }

        var identifier: String {
            switch self {
            case .general: "settings-general"
            case .appearance: "settings-appearance"
            case .terminal: "settings-terminal"
            case .monitor: "settings-monitor"
            case .costs: "settings-costs"
            case .menuBar: "settings-menubar"
            case .security: "settings-security"
            case .keys: "settings-keys"
            case .ai: "settings-ai"
            case .shortcuts: "settings-shortcuts"
            case .quickCommands: "settings-quick-commands"
            case .backup: "settings-backup"
            case .account: "settings-account"
            case .about: "settings-about"
            }
        }
    }

    private let registry: ShortcutRegistry
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale
    @Environment(\.updates) private var updates
    @State private var query = ""
    @State private var target: String?
    @State private var slide = PanelSlide()

    public init(registry: ShortcutRegistry) {
        self.registry = registry
    }

    public var body: some View {
        let theme = settings.theme
        let matches = SettingsSearch.matches(query, shortcuts: settings.shortcuts.map(\.action), account: app.cloud.snapshot.accountActive,
                                             updates: updates.map { UpdateButton(updates: $0).title != nil } ?? false)
        HStack(spacing: 0) {
            SlidingPanel(
                dock: .leading,
                target: PanelSlide.Target(stage: window.showsSettingsSidebar(settings) ? .open : .closed, place: PanelPlace(area: window.size)),
                slide: $slide, extent: { $0 == .closed ? 0 : CGFloat(theme.metrics.sidebarWidth) }
            ) { _ in
                VStack(spacing: 0) {
                    CommandField(text: query, placeholder: L("ui-settings-search"), identifier: "settings-search", icon: .magnifyingGlass) {
                        query = $0
                    } command: { selector in
                        switch selector {
                        case #selector(NSResponder.insertNewline(_:)):
                            if let first = matches.first { open(first) }
                            return true
                        case #selector(NSResponder.cancelOperation(_:)) where !query.isEmpty:
                            query = ""
                            return true
                        default: return false
                        }
                    }
                    .padding(.bottom, theme.spacing(3))
                    if query.isEmpty { categories } else { results(matches) }
                    Spacer(minLength: 0)
                    Text(L("ui-settings-immediate"))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(theme.spacing(2))
                }
                .padding(theme.spacing(1))
                .frame(maxHeight: .infinity, alignment: .top)
                .background(theme.color(.panel))
            }
            if window.settingsCategory == .keys {
                KeysSection().modifier(PageEntrance())
            } else {
                ScrollViewReader { proxy in
                    ScrollView {
                        VStack(alignment: .leading, spacing: theme.spacing(5)) {
                            if window.settingsCategory != .quickCommands && window.settingsCategory != .shortcuts {
                                Text(L(window.settingsCategory.titleID))
                                    .font(Font(theme.font(.dialogTitle)))
                                    .foregroundStyle(theme.color(.textEmphasis))
                                    .accessibilityAddTraits(.isHeader)
                            }
                            section
                        }
                        .frame(maxWidth: theme.spacing(6) * 25, alignment: .leading)
                        .padding(theme.spacing(6))
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .modifier(PageEntrance())
                        .id(window.settingsCategory)
                        .overlayScrollers()
                    }
                    .task(id: target) {
                        guard let target else { return }
                        await Task.yield()
                        proxy.scrollTo(target, anchor: .top)
                        self.target = nil
                    }
                }
            }
        }
        .modifier(ContentChange(id: window.settingsCategory))
        .onChange(of: window.settingsSidebarFits(settings), initial: true) { _, fits in
            if fits && window.settingsSidebar == true { window.settingsSidebar = nil }
        }
    }

    private var categories: some View {
        VStack(spacing: 0) {
            ForEach(Category.allCases, id: \.self) { item in
                NavRow(title: L(item.titleID), alert: item == .account && app.cloud.snapshot.sidebarAlert, selected: item == window.settingsCategory, fill: .selectionNav) {
                    window.settingsCategory = item
                }
                .accessibilityIdentifier(item.identifier)
            }
        }
        .slidingSelection(window.settingsCategory)
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            if let item = Category.allCases.neighbour(of: window.settingsCategory, moving: direction, vertical: true) {
                window.settingsCategory = item
            }
        }
    }

    @ViewBuilder private func results(_ matches: [SettingsMatch]) -> some View {
        let theme = settings.theme
        if matches.isEmpty {
            EmptyPage("ui-search-empty", identifier: "settings-search-empty")
                .fixedSize(horizontal: false, vertical: true)
                .padding(theme.spacing(2))
        } else {
            ScrollView {
                VStack(spacing: theme.spacing(0)) {
                    ForEach(Array(matches.enumerated()), id: \.element) { index, match in
                        NavRow(title: match.title, badge: match.anchor == nil ? nil : L(match.category.titleID), selected: false, fill: .selectionNav) {
                            open(match)
                        }
                        .rokanTooltip(match.title, when: .truncated)
                        .accessibilityIdentifier("settings-search-result-\(index)")
                    }
                }
                .overlayScrollers(fade: .panel)
            }
        }
    }

    private func open(_ match: SettingsMatch) {
        target = SettingsSearch.open(match, window: window)
        query = ""
    }

    @ViewBuilder private var section: some View {
        let rows = window.settingsRows
        switch window.settingsCategory {
        case .general: GeneralSection(rows: rows)
        case .appearance: AppearanceSection(rows: rows)
        case .terminal: TerminalSection(rows: rows)
        case .monitor: MonitorSection(rows: rows)
        case .costs: CostsSection(rows: rows)
        case .menuBar: MenuBarSection(rows: rows)
        case .security: SecuritySection(rows: rows)
        case .keys: KeysSection()
        case .ai: AiSettings()
        case .shortcuts: ShortcutsSection(registry: registry, rows: rows)
        case .quickCommands: QuickCommandsSection()
        case .backup: BackupSection()
        case .account: AccountSection { target = "ui-cloud-history" }
        case .about: AboutSection()
        }
    }
}
