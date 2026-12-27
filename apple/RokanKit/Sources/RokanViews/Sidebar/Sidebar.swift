// Sidebar model shared by overview and terminal. Keep group members as counted runs for SidebarTable to load
// on demand. Group naming lives in WindowState across remounts. Its field generation doubles as a focus request
// and a save ticket. Lock the submitting field and ignore late results after cancellation or reopening.
// SidebarTop shows the dock controls outside the leading dock only, as the top bar has the button that collapses that one.
import RokanCore
import RokanKit
import SwiftUI

enum SidebarLine: Equatable {
    enum Key: Hashable {
        case scope(Int), title(String), groupError, nameField, group(String), heading(String?), hosts(String?), session(String)
        case forward(String), tags
    }

    case scope(Int, count: String?, selected: Bool)
    case title(String, add: String?)
    case groupError(String)
    case nameField(depth: Int)
    case group(GroupNode, depth: Int, expanded: Bool, selected: Bool)
    case heading(group: String?, name: String, depth: Int, expanded: Bool)
    case hosts(group: String?, count: Int, depth: Int)
    case session(SessionView)
    case forward(ForwardRow)
    case tags([TagCount], selected: String?)

    var rows: Int {
        if case .hosts(_, let count, _) = self { count } else { 1 }
    }

    var key: Key {
        switch self {
        case .scope(let index, _, _): .scope(index)
        case .title(let id, _): .title(id)
        case .groupError: .groupError
        case .nameField: .nameField
        case .group(let group, _, _, _): .group(group.id)
        case .heading(let group, _, _, _): .heading(group)
        case .hosts(let group, _, _): .hosts(group)
        case .session(let session): .session(session.id)
        case .forward(let row): .forward(row.id)
        case .tags: .tags
        }
    }
}

@MainActor @Observable final class GroupNaming {
    enum Kind: Equatable {
        case new
        case rename(String)
    }

    private(set) var kind: Kind?
    private(set) var draft = ""
    private(set) var error: String?
    private(set) var field = 0
    private var saving: Int?

    var locked: Bool { kind != nil && saving == field }

    func edit(_ text: String) {
        guard !locked else { return }
        draft = text
    }

    func start(_ kind: Kind, draft: String) {
        field += 1
        self.kind = kind
        self.draft = draft
    }

    func cancel() {
        field += 1
        kind = nil
        error = nil
    }

    func show(_ error: String?) {
        self.error = error
    }

    func submit(_ sidebar: SidebarModel) async {
        guard let kind, saving != field else { return }
        let (field, name) = (field, draft)
        saving = field
        let error: String? = switch kind {
        case .new: await sidebar.createGroup(name: name)
        case .rename(let id): await sidebar.renameGroup(id: id, name: name)
        }
        if saving == field { saving = nil }
        guard field == self.field else { return }
        self.error = error
        if error == nil { self.kind = nil }
    }
}

@MainActor struct SidebarModel {
    let model: AppModel
    let hosts: HostsStore
    let sessions: SessionsStore
    let editor: EditorStore
    let settings: SettingsStore
    let window: WindowState
    let confirmer: any Confirmer

    static let scopes: [(scope: Scope, name: String, labelID: String, icon: Icon)] = [
        (.all, "all", "ui-scope-all", .hardDrives),
        (.favorites, "favorites", "ui-scope-favorites", .star),
        (.recent, "recent", "ui-scope-recent", .clock),
    ]

    enum Section {
        case scopes, groups, hosts, sessions, forwards, tags
    }

    static func sections(page: AppPage) -> [Section] {
        page == .terminal ? [.hosts, .forwards] : [.scopes, .groups, .sessions, .forwards, .tags]
    }

    static func usage(_ usage: HostUsage?, selected: Bool) -> (text: String, color: ThemeColorName)? {
        guard let usage, !usage.sidebarText.isEmpty else { return nil }
        let color: ThemeColorName = switch usage.sidebarTone {
        case .alert: .textAlert
        case .high: .statusWarn
        case .stale: .textTertiary
        case .normal, nil: selected ? .textSecondary : .textTertiary
        }
        return (usage.sidebarText, color)
    }

    static func spoken(_ host: GroupHost, usage: HostUsage?) -> String {
        let status = host.statusText
        guard let usage else { return status }
        let cpu = usage.cpuText.isEmpty ? nil : MonitorPanel.spoken(L("ui-sidebar-cpu", ["percent": usage.cpuText]), usage.cpuLevel)
        let disk = usage.diskLevel == .alert && !usage.diskText.isEmpty
            ? MonitorPanel.spoken(L("ui-sidebar-disk", ["percent": usage.diskText]), .alert) : nil
        return [status, cpu, disk].compactMap(\.self).joined(separator: ", ")
    }

    static func count(_ n: UInt32) -> String {
        labelCount(id: "ui-sidebar-count", n: n)
    }

    static func identifier(session: SessionView) -> String {
        "sidebar-session-\(session.id)"
    }

    static func identifier(host: GroupHost) -> String {
        "sidebar-host-\(host.id)"
    }

    func count(_ scope: Scope) -> String? {
        switch scope {
        case .all where hosts.snapshot.total > 0: Self.count(hosts.snapshot.total)
        case .favorites where hosts.snapshot.favorites > 0: Self.count(hosts.snapshot.favorites)
        default: nil
        }
    }

    func lines(page: AppPage, forwards: [ForwardRow], naming: GroupNaming) -> [SidebarLine] {
        var lines: [SidebarLine] = []
        for section in Self.sections(page: page) {
            switch section {
            case .scopes:
                lines += Self.scopes.enumerated().map { .scope($0.offset, count: count($0.element.scope), selected: isSelected($0.element.scope)) }
            case .groups:
                lines.append(.title("ui-sidebar-groups", add: "sidebar-group-new"))
                if let error = naming.error { lines.append(.groupError(error)) }
                if naming.kind == .new { lines.append(.nameField(depth: 0)) }
                lines += groups(naming: naming, terminal: false)
            case .hosts:
                lines += groups(naming: naming, terminal: true)
            case .sessions:
                guard !sessionList.isEmpty else { continue }
                lines.append(.title("ui-sidebar-sessions", add: nil))
                lines += sessionList.map { .session($0) }
            case .forwards:
                lines.append(.title("ui-nav-forwards", add: "sidebar-forward-new"))
                lines += forwards.map { .forward($0) }
            case .tags:
                let tags = hosts.snapshot.tagCounts
                guard !tags.isEmpty else { continue }
                lines.append(.title("ui-sidebar-tags", add: nil))
                let selected: String? = if case .tag(let tag) = hosts.snapshot.scope { tag } else { nil }
                lines.append(.tags(tags, selected: selected))
            }
        }
        return lines
    }

    var sessionList: [SessionView] {
        sessions.snapshot.sessions
    }

    func groupLines(terminal: Bool) -> [GroupLine] {
        let snapshot = hosts.snapshot
        return RokanCore.groupLines(
            groups: snapshot.groups, ungrouped: snapshot.ungrouped, filtered: !snapshot.query.isEmpty, terminal: terminal,
            toggled: terminal ? Array(window.collapsedGroups) : Array(window.expandedGroups)
        )
    }

    private func groups(naming: GroupNaming, terminal: Bool) -> [SidebarLine] {
        groupLines(terminal: terminal).map { line in
            switch line {
            case .group(let group, let depth, let open) where terminal:
                .heading(group: group.id, name: group.name, depth: Int(depth), expanded: open)
            case .group(let group, let depth, _) where naming.kind == .rename(group.id): .nameField(depth: Int(depth))
            case .group(let group, let depth, let open):
                .group(group, depth: Int(depth), expanded: open, selected: isSelected(.group(id: group.id)))
            case .ungrouped(let open): .heading(group: nil, name: L("hosts-ungrouped"), depth: 0, expanded: open)
            case .hosts(let group, let count, let depth): .hosts(group: group, count: Int(count), depth: Int(depth))
            }
        }
    }

    func toggleHeading(_ group: String?) {
        if window.collapsedGroups.contains(group) {
            window.collapsedGroups.remove(group)
        } else {
            window.collapsedGroups.insert(group)
        }
    }

    func isFocused(host id: String) -> Bool {
        guard case .ssh(let connection, _) = sessions.focusedSession?.target else { return false }
        return connection == id
    }

    func isSelected(_ scope: Scope) -> Bool {
        hosts.snapshot.scope == scope
    }

    func select(_ scope: Scope) {
        hosts.setScope(scope)
        model.navigate(to: .overview)
    }

    func filter(_ query: String) {
        hosts.setQuery(query)
    }

    func setExpanded(_ expanded: Bool, group: String) {
        if expanded {
            window.expandedGroups.insert(group)
        } else {
            window.expandedGroups.remove(group)
        }
    }

    func toggle(group: String) {
        setExpanded(!window.expandedGroups.contains(group), group: group)
    }

    func key(_ key: KeyEquivalent, group: GroupNode, naming: GroupNaming) -> Bool {
        switch key {
        case .rightArrow: setExpanded(true, group: group.id)
        case .leftArrow: setExpanded(false, group: group.id)
        case .space: toggle(group: group.id)
        case .return:
            if isSelected(.group(id: group.id)) {
                naming.start(.rename(group.id), draft: group.name)
            } else {
                select(.group(id: group.id))
            }
        case .delete, .deleteForward:
            Task { if let error = await deleteGroup(group) { naming.show(error) } }
        default: return false
        }
        return true
    }

    func open(host id: String) async {
        let status = window.sidebarStatus
        let pick = status.start()
        status.finish(pick, error: await window.open(host: id, hosts: hosts, editor: editor, app: model))
    }

    func select(host id: String) async {
        if !hosts.focus(id: id) { await open(host: id) }
    }

    func newConnection() async {
        await window.newConnection(app: model, editor: editor)
    }

    func focus(session id: String) {
        window.restoreCenter(.terminal)
        sessions.focus(session: id)
        model.navigate(to: .terminal)
    }

    func createGroup(name: String) async -> String? {
        await hosts.createGroup(parent: nil, name: name).message
    }

    func renameGroup(id: String, name: String) async -> String? {
        await hosts.renameGroup(id: id, name: name).message
    }

    func deleteGroup(_ group: GroupNode) async -> String? {
        let confirmation = Confirmation(
            title: L("ui-group-delete-confirm"), message: group.name, action: L("ui-delete"), cancel: L("ui-cancel"),
            identifier: "group-delete"
        )
        guard await confirmer.confirm(confirmation) else { return nil }
        let error = await hosts.deleteGroup(id: group.id).message
        if error == nil { window.expandedGroups.remove(group.id) }
        return error
    }
}

struct SidebarTop<Field: View>: View {
    @ViewBuilder let field: () -> Field
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls
    @Environment(\.dockMover) private var mover

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            field()
            if let mover, mover.dock != .leading { dockControls }
        }
        .padding([.horizontal, .top], theme.spacing(1))
        .accessibilityElement(children: .contain)
        .dockMoves()
    }
}

public struct Sidebar: View {
    private let page: AppPage
    @Environment(AppModel.self) private var model
    @Environment(HostsStore.self) private var hosts
    @Environment(SessionsStore.self) private var sessions
    @Environment(ForwardsStore.self) private var forwards
    @Environment(TransfersStore.self) private var transfers
    @Environment(MonitorStore.self) private var monitor
    @Environment(EditorStore.self) private var editor
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(page: AppPage) {
        self.page = page
    }

    public var body: some View {
        let theme = settings.theme
        let sidebar = SidebarModel(
            model: model, hosts: hosts, sessions: sessions, editor: editor, settings: settings, window: window, confirmer: confirmer
        )
        VStack(alignment: .leading, spacing: theme.spacing(3)) {
            SidebarTop {
                CommandField(
                    text: hosts.snapshot.query, placeholder: L("ui-sidebar-filter"), identifier: "sidebar-filter", icon: .magnifyingGlass
                ) { sidebar.filter($0) }
            }
            Group {
                if let error = window.sidebarStatus.error {
                    ErrorText(text: error, role: .small)
                        .padding(.horizontal, theme.spacing(1))
                        .accessibilityIdentifier("sidebar-error")
                }
                SidebarTable(
                    sidebar: sidebar, forwards: forwards, monitor: monitor, naming: window.groupNaming, page: page,
                    theme: theme, reduceMotion: reduceMotion
                )
                if page == .terminal { footer(sidebar) }
            }
            .padding(.horizontal, theme.spacing(1))
        }
        .padding(.bottom, theme.spacing(1))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    @ViewBuilder private func footer(_ sidebar: SidebarModel) -> some View {
        let theme = settings.theme
        if let row = transfers.snapshot.firstRunning {
            TransferProgress(row: row, line: transfers.snapshot.runningText, identifier: "sidebar-transfer")
        }
        Button {
            Task { await sidebar.newConnection() }
        } label: {
            HStack(spacing: theme.spacing(1)) {
                Image(icon: .plus).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                Text(L("ui-host-new"))
            }
            .lineLimit(1)
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .accessibilityIdentifier("sidebar-host-new")
    }
}
