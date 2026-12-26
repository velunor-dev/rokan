import RokanCore
import RokanKit
import SwiftUI

struct AiKeyForm: View {
    let key: AccessKeyRow?
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    @Environment(WindowState.self) private var window
    @State private var name: String
    @State private var tier: Tier
    @State private var desktop: DesktopTier
    @State private var groups: Bool
    @State private var ids: Set<String>
    @State private var secretIds: Set<String>
    @State private var expiry: String
    @State private var date: Date
    @State private var expired = false
    private var theme: Theme { settings.theme }
    private var scope: AccessScope {
        groups ? .groups(ids: ids.sorted()) : .connections(ids: ids.sorted())
    }

    init(key: AccessKeyRow?) {
        self.key = key
        _name = State(initialValue: key?.name ?? "")
        _tier = State(initialValue: key?.tier ?? .readOnly)
        _desktop = State(initialValue: key?.desktop ?? .none)
        switch key?.scope {
        case .groups(let ids):
            _groups = State(initialValue: true)
            _ids = State(initialValue: Set(ids))
        case .connections(let ids):
            _groups = State(initialValue: false)
            _ids = State(initialValue: Set(ids))
        case nil:
            _groups = State(initialValue: false)
            _ids = State(initialValue: [])
        }
        _secretIds = State(initialValue: Set(key?.secretIds ?? []))
        _expiry = State(initialValue: key?.expiresAt == nil ? "never" : "current")
        let now = Date.now
        let current = key?.expiresAt.map { Date(timeIntervalSince1970: Double($0)) }
        _date = State(initialValue: current.flatMap { $0 > now ? $0 : nil } ?? now.addingTimeInterval(86400))
    }

    private var expiration: Int64? {
        switch expiry {
        case "never": nil
        case "current": key?.expiresAt
        case "custom": Self.customExpiration(date)
        default:
            Int(expiry).flatMap { Calendar.current.date(byAdding: .day, value: $0, to: .now) }
                .map { Int64($0.timeIntervalSince1970) }
        }
    }

    static func customExpiration(_ date: Date) -> Int64? {
        let seconds = Int64(date.timeIntervalSince1970)
        return seconds > Int64(Date.now.timeIntervalSince1970) ? seconds : nil
    }

    private var expiryChoices: [Choice<String>] {
        var choices = ["7", "30", "90"].map {
            Choice(value: $0, title: L("ui-cert-days", ["days": $0]), identifier: "ai-expiry-" + $0)
        }
        choices.append(Choice(value: "never", title: L("ui-ai-never"), identifier: "ai-expiry-never"))
        choices.append(Choice(value: "custom", title: L("ui-manage-custom"), identifier: "ai-expiry-custom"))
        if let stamp = key?.expiresAt {
            choices.insert(Choice(value: "current", title: L("ui-ai-until", ["date": displayDate(seconds: stamp, style: .calendar)]), identifier: "ai-expiry-current"), at: 0)
        }
        return choices
    }

    var body: some View {
        let ticket = ai.presentation
        let names = AiNames(hosts)
        FormDialog(title: L(key == nil ? "ui-ai-new" : "ui-ai-edit"), close: ai.dismiss, width: .medium, windowHeight: window.size.height) {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                TextInput("ui-key-name", text: $name, identifier: "ai-name", focusOnAppear: true)
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    caption(L("ui-ai-expires"))
                    Dropdown(titleID: "ui-ai-expires", identifier: "ai-expiry", choices: expiryChoices,
                             selected: expiry, fills: true) { expiry = $0 }
                    if expiry == "custom" {
                        DatePicker(L("ui-ai-expires"), selection: $date)
                            .labelsHidden().accessibilityIdentifier("ai-date")
                            .onChange(of: date) { expired = false }
                        if expired || expiration == nil { ErrorText(text: L("ui-ai-future")) }
                    }
                }.frame(width: CGFloat(theme.metrics.sidebarWidth))
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                caption(L("ui-ai-tier"))
                SegControl(labelID: "ui-ai-tier", choices: AiPage.tiers, selected: tier) {
                    tier = $0
                    desktop = desktopTierFor(tier: $0, desktop: desktop)
                }
                if tier == .full { warning(names.members(scope).runWarning) } else { caption(L("ui-ai-read")) }
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                caption(L("ai-desktop"))
                SegControl(labelID: "ai-desktop", choices: AiPage.desktops(tier), selected: desktop) { desktop = $0 }
                caption(desktopNote(desktop: desktop))
                if desktop != .none {
                    warning(L("ai-desktop-warning"))
                    caption(L("ai-desktop-hosts-note"))
                }
            }
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    caption(L("ui-ai-scope") + " · " + L("ui-ai-selected", ["n": String(ids.count)])).rokanTooltip(L("ui-tip-ai-scope"))
                    choices {
                        SegControl(labelID: "ui-ai-scope", choices: [
                            Choice(value: true, title: L("ui-ai-groups"), identifier: "ai-groups"),
                            Choice(value: false, title: L("ui-ai-hosts"), identifier: "ai-hosts"),
                        ], selected: groups, size: .compact) { value in
                            if value != groups { ids.removeAll(); groups = value }
                        }
                    } rows: {
                        if groups {
                            ForEach(names.groups, id: \.id) { group in
                                check(group.id, names.paths[group.id] ?? group.name, in: $ids,
                                      detail: L("ui-panel-hosts-count", ["n": String(group.count)]))
                            }
                        } else {
                            ForEach(names.targets, id: \.id) { host in
                                check(host.id, host.name, in: $ids, detail: host.address)
                            }
                        }
                    }
                    if groups { caption(L("ui-ai-groups-note")) }
                }
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    caption(SecretLabels.title + " · " + L("ui-ai-selected", ["n": String(secretIds.count)]))
                    choices { EmptyView() } rows: {
                        if ai.secrets.isEmpty { caption(SecretLabels.empty) }
                        ForEach(ai.secrets, id: \.id) { secret in
                            check(secret.id, secret.name, in: $secretIds, detail: SecretLabels.variables + " " + String(secret.vars.count),
                                  platform: secret.platform)
                        }
                    }
                    caption(L("ui-ai-secret-grant-note"))
                }
            }
            if let error = ai.error { ErrorText(text: error) }
        } actions: {
            Button(L("ui-cancel"), action: ai.dismiss).buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L(key == nil ? "ui-ai-new" : "ui-save")) {
                let title = name.trimmingCharacters(in: .whitespacesAndNewlines)
                let expiration = self.expiration
                guard expiry == "never" || expiration != nil else { expired = true; return }
                ai.saveKey(ticket: ticket, id: key?.id, name: title, tier: tier, desktop: desktop, scope: scope, expiresAt: expiration, secretIds: secretIds.sorted())
            }
            .keyboardShortcut(.defaultAction)
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .accessibilityIdentifier("ai-save")
            .disabled(name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ||
                      (key == nil && ids.isEmpty && secretIds.isEmpty) || (expiry != "never" && expiration == nil))
        }
        .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
        .disabled(ai.saving)
    }

    private func caption(_ text: String) -> some View {
        Text(text).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func warning(_ text: String) -> some View {
        Label(text, icon: .warning)
            .imageScale(.small)
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textAlert))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func choices(@ViewBuilder header: () -> some View, @ViewBuilder rows: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            header()
            ScrollView {
                LazyVStack(alignment: .leading, spacing: theme.spacing(0), content: rows)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .overlayScrollers()
            }
        }
        .padding(theme.spacing(1))
        .frame(maxWidth: .infinity)
        .frame(height: CGFloat(theme.metrics.dockMin))
        .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
    }

    private func check(_ id: String, _ label: String, in selection: Binding<Set<String>>, detail: String,
                       platform: SecretPlatform? = nil) -> some View {
        Toggle(isOn: Binding(get: { selection.wrappedValue.contains(id) }, set: { on in
            if on { selection.wrappedValue.insert(id) } else { selection.wrappedValue.remove(id) }
        })) {
            HStack(spacing: theme.spacing(1)) {
                if let platform { Image(icon: platform.symbol).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(platform.label) }
                Text(label).font(Font(theme.font(platform == nil ? .body : .mono))).rokanTooltip(label, when: .truncated)
                Spacer(minLength: 0)
                caption(detail).rokanTooltip(detail, when: .truncated)
            }.lineLimit(1)
        }
        .toggleStyle(RokanCheckbox())
        .accessibilityIdentifier((platform == nil ? "ai-target-" : "ai-grant-") + id)
    }
}

struct CreatedKeySheet: View {
    let key: CreatedKey
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var board
    @State private var contentHeight: CGFloat?

    var body: some View {
        let theme = settings.theme
        FormDialog(title: L("ui-ai-created"), close: ai.dismiss, width: .medium) {
            ErrorText(text: L("ui-ai-once"))
            let limit = CGFloat(theme.metrics.h44) * 9
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(2)) {
                    Text(verbatim: key.secret).font(Font(theme.font(.mono))).textSelection(.enabled)
                    if let config = key.mcpConfig {
                        Text(L("ui-ai-config"))
                        CopyLine(value: config, title: "ui-ai-copy-config", identifier: "ai-copy-config") { ai.copyConfig(to: board) }
                    } else {
                        Text(ai.servers.mcpEnabled ? ai.servers.lastError ?? L("ai-mcp-failed") : L("ui-ai-mcp-off"))
                            .foregroundStyle(theme.color(.textSecondary))
                    }
                    Text(L("ui-ai-env"))
                    CopyLine(value: key.envLine, title: "ui-ai-copy-env", identifier: "ai-copy-env") { ai.copyEnvironment(to: board) }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                .overlayScrollers()
            }
            .frame(height: min(contentHeight ?? limit, limit))
        } actions: {
            Button(L("ui-done"), action: ai.dismiss).buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
        }
        .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
    }
}

struct ArgumentsSheet: View {
    let arguments: String
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        FormDialog(title: L("ui-ai-args"), close: ai.dismiss, width: .medium) {
            ScrollView {
                Text(verbatim: arguments).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.text))
                    .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).overlayScrollers()
            }.frame(maxHeight: CGFloat(theme.metrics.bottomHeight))
        } actions: {
            Button(L("ui-close"), action: ai.dismiss).buttonStyle(RokanButtonStyle(kind: .secondary))
        }
    }
}
