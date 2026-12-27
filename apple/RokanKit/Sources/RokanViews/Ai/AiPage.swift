import RokanCore
import RokanKit
import SwiftUI

struct AiPresentation: ViewModifier {
    @Environment(AiStore.self) private var ai
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window

    func body(content: Content) -> some View {
        let active = app.page == .ai && !app.lock.locked
        content
            .onChange(of: active && window.visible, initial: true) { _, visible in ai.setVisible(visible) }
            .task(id: active) {
                if active { await ai.reload() } else { ai.dismiss() }
            }
            .sheet(isPresented: Binding(get: { active && ai.sheet != nil }, set: { if !$0 { ai.dismiss() } })) {
                Group {
                    if let key = ai.created {
                        CreatedKeySheet(key: key)
                    } else if let arguments = ai.arguments {
                        ArgumentsSheet(arguments: arguments)
                    } else if ai.sheet == .key {
                        AiKeyForm(key: ai.editing)
                    } else if let draft = ai.secretDraft {
                        AiSecretForm(draft: draft)
                    }
                }
                .interactiveDismissDisabled(ai.saving)
                .dropdownHost()
            }
    }
}

struct AiSidebar: View {
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            ForEach(AiStore.Section.allCases, id: \.self) { section in
                let badge: String? = switch section {
                case .keys: String(ai.keys.count)
                case .secrets: String(ai.secrets.count)
                default: nil
                }
                NavRow(title: section.title, icon: section.icon, badge: badge, selected: section == ai.section) {
                    ai.section = section
                }
                .accessibilityLabel(section.title)
                .accessibilityIdentifier("ai-\(section)")
            }
        }
        .focusable(interactions: .activate)
        .onMoveCommand { direction in
            if let next = AiStore.Section.allCases.neighbour(of: ai.section, moving: direction, vertical: true) {
                ai.section = next
            }
        }
        .padding(theme.spacing(1))
        .frame(maxHeight: .infinity, alignment: .top)
        .background(theme.color(.panel))
    }
}

private extension AiStore.Section {
    var icon: Icon {
        switch self {
        case .keys: .key
        case .secrets: .lock
        case .calls: .listBullets
        case .clients: .link
        }
    }

    @MainActor var title: String {
        switch self {
        case .keys: L("ui-ai-keys")
        case .secrets: SecretLabels.title
        case .calls: L("ui-ai-calls")
        case .clients: L("ui-ai-clients")
        }
    }
}

struct PausedKeysBanner: View {
    @Environment(AiStore.self) private var ai

    var body: some View {
        if ai.pausedKeyCount > 0 {
            CloudBanner(text: L("ui-cloud-keys-paused", ["n": String(ai.pausedKeyCount)]), detail: L("ui-cloud-keys-check")) {
                Button(L("ui-cloud-keys-enable")) { Task { await ai.enableKey() } }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .disabled(ai.saving)
                    .accessibilityIdentifier("ai-enable-all")
            }.rokanTooltip(L("ui-tip-key-paused"))
        }
    }
}

struct EnableKeyButton: View {
    let key: AccessKeyRow
    @Environment(AiStore.self) private var ai

    var body: some View {
        Button(L("ui-cloud-key-enable")) { Task { await ai.enableKey(key) } }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .disabled(ai.saving)
            .accessibilityIdentifier("ai-enable-\(key.id)")
    }
}

struct AiPage: View {
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings

    static var tiers: [Choice<Tier>] {
        [Choice(value: .readOnly, title: Tier.readOnly.permission, identifier: "ai-read"),
         Choice(value: .full, title: Tier.full.permission, identifier: "ai-run")]
    }

    static func desktops(_ tier: Tier) -> [Choice<DesktopTier>] {
        [(DesktopTier.none, "ai-desktop-none"), (.view, "ai-desktop-view"), (.control, "ai-desktop-control")].map { desktop, id in
            let enabled = desktopTierFor(tier: tier, desktop: desktop) == desktop
            return Choice(value: desktop, title: desktopLabel(desktop: desktop), identifier: id, enabled: enabled,
                          help: enabled ? nil : L("ai-desktop-needs-run"))
        }
    }

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            PausedKeysBanner()
            if let error = ai.error ?? ai.servers.lastError {
                PanelHeader {
                    ErrorText(text: error).rokanTooltip(error, when: .truncated)
                    Spacer()
                    if ai.error != nil { IconButton(labelID: "ui-close", identifier: "ai-close-error") { ai.error = nil } }
                }
            }
            switch ai.section {
            case .keys: AiKeys()
            case .secrets: AiSecrets()
            case .calls: AiCalls(compact: false)
            case .clients: AiClients()
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .background(theme.color(.background))
    }
}

@MainActor struct AiNames {
    let targets: [BatchTarget]
    let hosts: [String: BatchTarget]
    let groups: [GroupNode]
    let paths: [String: String]

    init(_ store: HostsStore) {
        targets = store.commandTargets()
        hosts = Dictionary(uniqueKeysWithValues: targets.map { ($0.id, $0) })
        groups = store.snapshot.groups
        paths = groups.paths
    }

    func scope(_ key: AccessKeyRow) -> [String] {
        switch key.scope {
        case .connections(let ids): ids.map { hosts[$0]?.name ?? $0 }
        case .groups(let ids): ids.map { paths[$0] ?? $0 }
        }
    }

    func members(_ scope: AccessScope) -> [BatchTarget] {
        switch scope {
        case .connections(let ids):
            return ids.compactMap { hosts[$0] }
        case .groups(let ids):
            var selected = Set(ids)
            for group in groups {
                if let parent = group.parent, selected.contains(parent) { selected.insert(group.id) }
            }
            return targets.filter { $0.group.map(selected.contains) == true }
        }
    }

    func summary(_ key: AccessKeyRow) -> String {
        let rows = members(key.scope)
        let labels = scope(key)
        var text = labels.first ?? "—"
        if labels.count > 1 { text += " +\(labels.count - 1)" }
        if case .groups = key.scope { text += " · " + L("ui-panel-hosts-count", ["n": String(rows.count)]) }
        if let user = rows.commonUser { text += " · " + user }
        return text
    }
}

extension Array where Element == GroupNode {
    var paths: [String: String] {
        reduce(into: [:]) { paths, group in
            let parent = group.parent.flatMap { paths[$0] }
            paths[group.id] = parent.map { $0 + " / " + group.name } ?? group.name
        }
    }
}

extension Array where Element == BatchTarget {
    var commonUser: String? {
        guard let user = first?.user, !user.isEmpty, allSatisfy({ $0.user == user }) else { return nil }
        return user
    }

    @MainActor var runWarning: String {
        commonUser.map { L("ui-ai-run-as", ["user": $0]) } ?? L("ui-ai-run")
    }
}

extension ServersSnapshot {
    var mcpState: DotState {
        guard mcpEnabled else { return .offline }
        if mcpListening { return .ok }
        return lastError == nil ? .offline : .alert
    }
}

private struct AiKeys: View {
    @Environment(AiStore.self) private var ai
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var board
    @State private var filter = 0
    @State private var hovered: String?
    @FocusState private var focus: String?
    private var theme: Theme { settings.theme }

    var body: some View {
        let names = AiNames(hosts)
        let validity = ai.validity
        let rows = ai.keys.filter { filter == 0 || validity[$0.id]?.active == (filter == 1) }
        let counts = Dictionary(grouping: ai.history, by: \.keyId).mapValues(\.count)
        let active = validity.values.count(where: \.active)
        let totals = [ai.keys.count, active, ai.keys.count - active]
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Text(L("ui-ai-keys")).font(Font(theme.font(.title))).rokanTooltip(L("ui-tip-ai-key"))
            SegControl(labelID: "ui-ai-keys", choices: ["ui-ai-all", "ui-ai-active", "ui-ai-inactive"].enumerated().map {
                Choice(value: $0.offset, title: L($0.element), identifier: "ai-state-\($0.offset)", detail: String(totals[$0.offset]))
            }, selected: filter, size: .compact) { filter = $0 }
            Spacer(minLength: 0)
            Button { ai.edit() } label: { Label(L("ui-ai-new"), icon: .plus) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("ai-new")
                .padding(.trailing, theme.spacing(1))
        }
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Text(L("ui-ai-mcp")).fontWeight(.semibold).rokanTooltip(L("ui-tip-mcp"))
            AiSwitch(mcp: true, identifier: "ai-mcp")
            StatusDot(state: ai.servers.mcpState)
                .accessibilityLabel(L(ai.servers.mcpState == .ok ? "ui-ai-listening" : "ui-ai-stopped"))
            Text(ai.servers.mcpAddress).font(Font(theme.font(.mono))).textSelection(.enabled)
            IconButton(icon: .copy, labelID: "ui-menu-copy", identifier: "ai-copy-url") { board.copy(ai.servers.mcpAddress) }
            Text(L("ui-ai-local")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer(minLength: 0)
        }
        columns(nil, validity: nil, scope: L("ui-ai-scope"), count: L("ui-ai-count"))
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .frame(height: CGFloat(theme.metrics.h28))
        ScrollView {
            LazyVStack(spacing: 0) {
                if rows.isEmpty { ListRow(text: L("ui-ai-no-keys")) }
                ForEach(rows, id: \.id) { row in
                    columns(row, validity: validity[row.id], scope: names.summary(row), count: String(counts[row.id] ?? 0))
                        .frame(height: CGFloat(theme.metrics.h32))
                        .background(ai.selection == row.id ? theme.color(.selectionRow) : .clear)
                        .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                        .contentShape(Rectangle())
                        .onHover { over in
                            if over { hovered = row.id }
                            else if hovered == row.id { hovered = nil }
                        }
                    ForEach(ai.pauses.filter { $0.keyId == row.id && row.revokedAt == nil }, id: \.connectionId) { pause in
                        let host = names.hosts[pause.connectionId]?.name ?? pause.connectionId
                        PanelHeader {
                            Label(L("ui-ai-paused") + " · " + row.name + " · " + host, icon: .warning)
                                .foregroundStyle(theme.color(.textAlert)).rokanTooltip(host, when: .truncated)
                            Spacer(minLength: 0)
                            Button(L("ui-ai-resume")) { Task { await ai.resume(pause, host: host, using: confirmer) } }
                                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                        }
                    }
                }
            }
            .overlayScrollers()
        }
        .onChange(of: rows.map(\.id), initial: true) { _, ids in
            if !ids.contains(ai.selection ?? "") { ai.selection = ids.first }
        }
        .onMoveCommand { direction in
            if let id = rows.map(\.id).neighbour(of: ai.selection ?? "", moving: direction, vertical: true) {
                ai.selection = id
                focus = id
            }
        }
    }

    private func columns(_ key: AccessKeyRow?, validity: KeyValidity?, scope: String, count: String) -> some View {
        let unit = theme.spacing(6)
        return HStack(spacing: theme.spacing(1)) {
            Button {
                ai.selection = key?.id
            } label: {
                HStack(spacing: theme.spacing(1)) {
                    if let validity { StatusDot(state: validity.active ? .ok : .offline) }
                    HStack(spacing: theme.spacing(1)) {
                        Text(key?.name ?? L("ui-key-name")).rokanTooltip(key?.name ?? "", when: .truncated)
                        if let key {
                            Text(key.prefix).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textTertiary))
                                .fixedSize().rokanTooltip(key.prefix, when: .truncated)
                        }
                    }.frame(maxWidth: .infinity, alignment: .leading)
                    Group {
                        if let key { Mark(text: key.tier.permission).rokanTooltip(L(key.tier == .full ? "ui-ai-run" : "ui-ai-read")) } else { Text(L("ui-ai-tier")) }
                    }.frame(width: unit * 4, alignment: .leading)
                    Text(scope).rokanTooltip(key == nil ? L("ui-tip-ai-scope") : scope, when: key == nil ? .always : .truncated)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    Text(validity?.text ?? L("ui-ai-expires")).rokanTooltip(validity?.text ?? "", when: .truncated)
                        .foregroundStyle(theme.color(validity?.expired == true ? .textAlert : .textSecondary))
                        .frame(width: unit * 3, alignment: .leading)
                    Text(key.map { $0.lastUsedAt.map { AiCalls.time($0, seconds: false) } ?? "—" } ?? L("ui-ai-last"))
                        .frame(width: unit * 3, alignment: .leading)
                    Text(count).frame(width: unit * 2, alignment: .trailing)
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(key == nil)
            .focused($focus, equals: key?.id)
            .accessibilityIdentifier("ai-key-\(key?.id ?? "header")")
            .accessibilityAddTraits(key != nil && ai.selection == key?.id ? .isSelected : [])
            if let key, key.paused, key.revokedAt == nil { EnableKeyButton(key: key) }
            HStack(spacing: theme.spacing(1)) {
                if let key, key.revokedAt == nil {
                    IconButton(icon: .pencilSimple, boxed: true, labelID: "ui-menu-edit", identifier: "ai-edit-\(key.id)") { ai.edit(key) }
                    IconButton(icon: .xCircle, boxed: true, labelID: "ui-ai-revoke", identifier: "ai-revoke-\(key.id)") {
                        Task { await ai.revoke(key, using: confirmer) }
                    }
                }
            }.frame(width: unit * 2)
                .rowActions(key != nil && (hovered == key?.id || ai.selection == key?.id))
        }
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(2))
    }
}

struct AiInspector: View {
    @Environment(AiStore.self) private var ai
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var controls

    var body: some View {
        let theme = settings.theme
        if let key = ai.selected {
            let names = AiNames(hosts)
            let members = names.members(key.scope)
            VStack(spacing: 0) {
                PanelHeader(height: CGFloat(theme.metrics.h44)) {
                    Image(icon: .key).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                    Text(key.name).font(Font(theme.font(.title))).lineLimit(1).rokanTooltip(key.name, when: .truncated)
                    Spacer(minLength: 0)
                    if key.revokedAt == nil {
                        IconButton(icon: .pencilSimple, labelID: "ui-menu-edit", identifier: "ai-inspector-edit") { ai.edit(key) }
                    }
                    controls
                }.dockMoves()
                ScrollView {
                    VStack(spacing: 0) {
                        DetailGroup(title: L("ui-ai-details")) {
                            VStack(spacing: 0) {
                                KeyValueLine(title: L("ui-key-created"), value: displayDate(seconds: key.createdAt, style: .calendar), identifier: "ai-date")
                                KeyValueLine(title: L("ui-ai-count"), value: String(ai.history.filter { $0.keyId == key.id }.count), identifier: "ai-count")
                                if let validity = ai.validity[key.id] {
                                    KeyValueLine(title: L("ui-ai-expires"), value: validity.text, color: validity.expired ? .textAlert : .text, identifier: "ai-validity")
                                }
                                KeyValueLine(title: L("ui-ai-key"), value: key.prefix, mono: true, identifier: "ai-prefix")
                            }
                        }
                        DetailGroup(title: L("ui-ai-tier")) {
                            VStack(spacing: 0) {
                                KeyValueLine(title: L("ui-ai-tier"), value: key.tier.permission, marked: true, identifier: "ai-detail-tier")
                                KeyValueLine(title: L("ai-desktop"), value: desktopLabel(desktop: key.desktop), marked: true, identifier: "ai-detail-desktop")
                            }
                            ForEach(keyAbilities(tier: key.tier, desktop: key.desktop), id: \.text) { ability in
                                ListRow(symbol: ability.allowed ? .check : .x, symbolColor: ability.allowed ? .statusOk : .textTertiary,
                                        text: ability.text, color: ability.allowed ? .text : .textTertiary)
                                    .accessibilityValue(ability.allowed ? "" : L("ai-desktop-none"))
                            }
                            if key.tier == .full {
                                Label(members.runWarning, icon: .warning)
                                    .foregroundStyle(theme.color(.textAlert))
                                    .frame(maxWidth: .infinity, alignment: .leading).padding(theme.spacing(2))
                            }
                        }
                        DetailGroup(title: L("ui-ai-scope")) {
                            if case .groups(let ids) = key.scope {
                                ForEach(ids, id: \.self) { id in
                                    let path = names.paths[id] ?? id
                                    Text(verbatim: path)
                                        .fixedSize(horizontal: false, vertical: true)
                                        .frame(maxWidth: .infinity, alignment: .leading)
                                        .padding(.horizontal, theme.spacing(2))
                                        .rokanTooltip(path, when: .truncated).accessibilityLabel(path)
                                        .accessibilityIdentifier("ai-scope-group-\(id)")
                                }
                            }
                            ForEach(members, id: \.id) { host in
                                ListRow(state: host.connected ? .ok : .offline, text: host.name, meta: host.user,
                                        help: host.name + " · " + host.address)
                            }
                            if case .connections(let ids) = key.scope {
                                ForEach(ids.filter { names.hosts[$0] == nil }, id: \.self) { id in ListRow(text: id) }
                            }
                            if case .groups(let ids) = key.scope {
                                Text(L(ids.count == 1 ? "ui-ai-group-note" : "ui-ai-groups-note"))
                                    .foregroundStyle(theme.color(.textTertiary))
                                    .frame(maxWidth: .infinity, alignment: .leading).padding(theme.spacing(2))
                            }
                        }
                    }
                    .overlayScrollers(fade: .panel)
                }
                .background(theme.color(.panel))
            }.font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
        }
    }
}
