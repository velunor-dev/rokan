// Advanced connection editor. Take field focus only on initial entry so changing sections leaves the arrows
// with navigation. See EditorModel for the save ticket required by host-key removal.
import RokanCore
import RokanKit
import SwiftUI

struct EditorAdvanced: View {
    let model: EditorModel
    let focus: Bool
    @Environment(SettingsStore.self) private var settings
    @Environment(ForwardsStore.self) private var forwards
    @Environment(\.displayScale) private var displayScale

    private var theme: Theme { settings.theme }
    private var fields: EditorFields { EditorFields(model: model, theme: theme) }
    private var width: CGFloat { CGFloat(theme.metrics.editorAdvancedWidth) }

    var body: some View {
        let snapshot = model.editor.snapshot
        HStack(spacing: 0) {
            nav(snapshot)
            Rectangle()
                .fill(theme.color(.separator))
                .frame(width: CGFloat(theme.metrics.separator) / displayScale)
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(2)) {
                    EditorNotices(model: model)
                    section(snapshot)
                }
                .padding(theme.spacing(4))
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlayScrollers()
            }
            .id(model.section)
        }
    }

    private func nav(_ snapshot: EditorSnapshot) -> some View {
        let forwarded = UInt32(EditorForwardsModel(connection: snapshot.id, store: forwards).rows.count)
        return ScrollView {
            VStack(spacing: theme.spacing(0)) {
                ForEach(snapshot.pages, id: \.section) { page in
                    let count = page.section == .forwards ? forwarded : page.count
                    NavRow(title: page.title, badge: count > 0 ? "\(count)" : nil, selected: page.section == model.section) {
                        model.select(page.section)
                    }
                    .accessibilityIdentifier("editor-section-\(page.section)".lowercased())
                    .rokanTooltip(page.section == .deployments ? L("ui-tip-deployments") : "")
                }
            }
            .focusable(interactions: .activate)
            .onMoveCommand { direction in
                if let item = snapshot.pages.map(\.section).neighbour(of: model.section, moving: direction, vertical: true) {
                    model.select(item)
                }
            }
            .frame(width: CGFloat(theme.metrics.editorNavWidth))
            .padding(theme.spacing(2))
            .overlayScrollers()
        }
        .frame(width: CGFloat(theme.metrics.editorNavWidth) + 2 * theme.spacing(2))
        .frame(maxHeight: .infinity, alignment: .top)
        .background(theme.color(.panel))
    }

    @ViewBuilder private func section(_ snapshot: EditorSnapshot) -> some View {
        switch model.section {
        case .basic: basic(snapshot)
        case .auth: auth(snapshot)
        case .network: network(snapshot)
        case .session: session(snapshot)
        case .forwards: EditorForwards(model: EditorForwardsModel(connection: snapshot.id, store: forwards)).id(snapshot.id)
        case .hostKeys: hostKeys(snapshot.hostKeys)
        case .deployments: deployments(snapshot.deployments)
        case .notes: fields.input("ui-editor-notes", .text(.notes), identifier: "editor-notes", error: .notes)
        }
    }

    private func title(_ id: String) -> some View {
        Text(L(id))
            .font(Font(theme.font(.body)).weight(.semibold))
            .foregroundStyle(theme.color(.textEmphasis))
            .padding(.top, theme.spacing(1))
            .accessibilityAddTraits(.isHeader)
    }

    private func none(_ id: String) -> some View {
        Text(L(id))
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.textTertiary))
    }

    private func add(_ labelID: String, identifier: String, choices: [Choice<String>], kind: ButtonKind = .secondary, pick: @escaping @MainActor (String) -> Void) -> some View {
        MenuButton(labelID: labelID, value: "", identifier: identifier, choices: choices, selected: "", pick: pick) { open in
            Label(L(labelID), icon: .plus).modifier(ButtonFace(kind: kind, pressed: open))
        }
    }

    private func toggle(_ labelID: String, identifier: String, isOn: Binding<Bool>, note: String? = nil, hint: String = "") -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(2)) {
                Text(L(labelID))
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .accessibilityHidden(true)
                Spacer()
                Toggle(L(labelID), isOn: isOn)
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier(identifier)
                    .accessibilityHint(hint)
            }
            if let note {
                Text(L(note))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("\(identifier)-note")
            }
        }
    }

    @ViewBuilder private func basic(_ snapshot: EditorSnapshot) -> some View {
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            fields.input("ui-editor-user", .text(.user), identifier: "editor-user", error: .user, mono: true, focusOnAppear: focus && !model.navigated)
                .frame(width: width * 2 / 9)
            fields.input("ui-editor-host", .text(.host), identifier: "editor-host", error: .host, mono: true)
            fields.input("ui-editor-port", .text(.port), identifier: "editor-port", error: .port, mono: true)
                .frame(width: width * 18 / 215)
        }
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            fields.input("ui-editor-name", .text(.name), identifier: "editor-name", error: .name)
            fields.labeled("ui-editor-group", identifier: "editor-group", error: .group) {
                Dropdown(
                    titleID: "ui-editor-group", identifier: "editor-group", choices: model.groupChoices, selected: snapshot.group ?? "",
                    fills: true
                ) { model.setGroup($0) }
            }
        }
        fields.labeled("ui-editor-tags", identifier: "editor-tags", error: .tags) {
            ChipsField(
                tags: snapshot.tags, text: model.tagText, change: { model.typeTag($0) }, submit: { model.submitTag() },
                deleteBackward: { model.deleteTagBackward() }, remove: { model.removeTag($0) }
            )
        }
    }

    @ViewBuilder private func auth(_ snapshot: EditorSnapshot) -> some View {
        if !snapshot.auth.isEmpty {
            OrderedList(
                identifier: "editor-auth", ids: Array(snapshot.auth.indices), name: { model.authTitle(snapshot.auth[$0]) }, move: { model.moveAuth($0, up: $1) },
                remove: { model.removeAuth($0) }
            ) { index in
                if case .agentPath = snapshot.auth[index] {
                    fields.input("ui-auth-agent-path", .agentPath(index), identifier: "editor-agent-path-\(index)", mono: true)
                } else {
                    Text(model.authTitle(snapshot.auth[index]))
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textEmphasis))
                }
            }
            .rokanTooltip(L("ui-tip-auth-order"))
        }
        add("ui-editor-auth-add", identifier: "editor-auth-add", choices: model.authChoices) { model.addAuth($0) }
        fields.fieldError(.auth, identifier: "editor-auth")
        if snapshot.auth.contains(.password) { fields.password(snapshot) }
        if snapshot.passwordClearedOnSave { fields.warning("ui-editor-password-cleared", identifier: "editor-password-cleared") }
        toggle(
            "ui-editor-forward-agent", identifier: "editor-forward-agent",
            isOn: Binding { snapshot.forwardAgent } set: { model.setForwardAgent($0) }, note: "ui-editor-forward-agent-note", hint: L("ui-tip-forward-agent")
        ).rokanTooltip(L("ui-tip-forward-agent"))
    }

    @ViewBuilder private func network(_ snapshot: EditorSnapshot) -> some View {
        HStack {
            title("ui-editor-jump").rokanTooltip(L("ui-tip-jump"))
            Spacer()
            add("ui-editor-jump-add", identifier: "editor-jump-add", choices: model.jumpChoices, kind: .text) { model.addJump($0) }
        }
        if !snapshot.jump.isEmpty {
            OrderedList(
                identifier: "editor-jump", ids: snapshot.jump, name: { model.jumpTitle(snapshot.jump[$0]) }, move: { model.moveJump($0, up: $1) },
                remove: { model.removeJump($0) }
            ) { index in
                HStack(spacing: theme.spacing(2)) {
                    Text(model.jumpTitle(snapshot.jump[index]))
                        .font(Font(theme.font(.body)).weight(.medium))
                        .foregroundStyle(theme.color(.textEmphasis))
                    Text(model.jumpAddress(snapshot.jump[index]))
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.textSecondary))
                }
                .lineLimit(1)
                .truncationMode(.middle)
            }
        }
        fields.fieldError(.jump, identifier: "editor-jump")
        title("ui-editor-proxy")
        SegControl(labelID: "ui-editor-proxy", choices: model.proxyChoices, selected: snapshot.proxy?.kind) { model.setProxyKind($0) }.rokanTooltip(L("ui-tip-proxy"))
        fields.fieldError(.proxy, identifier: "editor-proxy")
        if snapshot.proxy != nil {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                fields.input("ui-editor-proxy-host", .proxyHost, identifier: "editor-proxy-host", mono: true)
                fields.input("ui-editor-port", .proxyPort, identifier: "editor-proxy-port", mono: true)
                    .frame(width: width * 18 / 215)
            }
            HStack(alignment: .bottom, spacing: theme.spacing(2)) {
                fields.input("ui-editor-user", .proxyUser, identifier: "editor-proxy-user")
                TextInput(
                    "ui-auth-password", text: Binding { model.proxyPassword.value } set: { model.typeProxyPassword($0) },
                    identifier: "editor-proxy-password", secure: true,
                    placeholder: snapshot.hasProxyPassword ? L("ui-editor-password-saved") : ""
                ) { model.commitProxyPassword() }
                if snapshot.hasProxyPassword {
                    Button(L("ui-editor-password-clear")) { model.clearProxyPassword() }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .accessibilityIdentifier("editor-proxy-password-clear")
                        .frame(height: CGFloat(theme.metrics.h32))
                }
            }
        }
        if snapshot.proxyPasswordClearedOnSave {
            fields.warning("ui-editor-proxy-password-cleared", identifier: "editor-proxy-password-cleared")
        }
    }

    @ViewBuilder private func session(_ snapshot: EditorSnapshot) -> some View {
        toggle("ui-editor-keep", identifier: "editor-keep", isOn: Binding { snapshot.keep } set: { model.setKeep($0) }, hint: L("ui-editor-keep-help"))
            .rokanTooltip(L("ui-editor-keep-help"))
        toggle(
            "ui-editor-shell-integration", identifier: "editor-shell-integration",
            isOn: Binding { snapshot.shellIntegration } set: { model.setShellIntegration($0) }, note: "ui-editor-shell-integration-note"
        )
        fields.input("ui-editor-startup", .text(.startup), identifier: "editor-startup", error: .startup, mono: true).rokanTooltip(L("ui-tip-startup"))
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            fields.labeled("ui-editor-keepalive", identifier: "editor-keepalive", error: .keepalive) {
                Dropdown(
                    titleID: "ui-editor-keepalive", identifier: "editor-keepalive", choices: model.keepaliveChoices,
                    selected: snapshot.keepalive, fills: true
                ) { model.setKeepalive($0) }
            }.rokanTooltip(L("ui-tip-keepalive"))
            .frame(width: width * 7 / 43)
            fields.labeled("ui-editor-encoding", identifier: "editor-encoding", error: .encoding) {
                Dropdown(
                    titleID: "ui-editor-encoding", identifier: "editor-encoding", choices: model.encodingChoices,
                    selected: snapshot.encoding, fills: true
                ) { model.setEncoding($0) }
            }.rokanTooltip(L("ui-tip-encoding"))
            .frame(width: width * 9 / 43)
        }
    }

    @ViewBuilder private func hostKeys(_ keys: [HostKeyRow]) -> some View {
        if keys.isEmpty { none("ui-editor-hostkeys-none") }
        ForEach(Array(keys.enumerated()), id: \.element.fingerprint) { index, key in
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                HStack(spacing: theme.spacing(2)) {
                    Text(key.algorithm)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textSecondary))
                    Text(key.fingerprint)
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.text))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    IconButton(labelID: "ui-remove", identifier: "editor-hostkey-\(index)-remove") {
                        let saves = model.saves
                        Task { await model.removeHostKey(key, from: saves) }
                    }
                }
                if let error = model.error(.hostKey(key.fingerprint)) {
                    ErrorText(text: error, role: .small)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("editor-hostkey-\(index)-error")
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("editor-hostkey-\(index)")
        }
    }

    @ViewBuilder private func deployments(_ rows: [DeploymentRow]) -> some View {
        if rows.isEmpty { none("ui-editor-deployments-none") }
        ForEach(rows, id: \.id) { row in
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    Text(row.keyName)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textEmphasis))
                    DeploymentState(status: row.status)
                    RevokeNotes(status: row.status)
                    if let detail = row.status.detail {
                        Text(detail)
                            .font(Font(theme.font(.small)))
                            .foregroundStyle(theme.color(.textSecondary))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let action = row.status.action {
                    ActionButton(
                        EditorModel.actionLabel(action), icon: nil, identifier: "editor-deployment-\(row.id)-action",
                        busy: model.deploying == row.id, error: model.error(.deployment(row.id))
                    ) {
                        Task { await model.deploy(row, action) }
                    }
                    .disabled(model.deploying != nil)
                }
                if let revoke = row.status.revokeAction {
                    ActionButton(
                        EditorModel.revokeLabel(revoke), icon: nil, identifier: "editor-deployment-\(row.id)-revoke",
                        role: .destructive, busy: model.deploying == row.id, error: model.error(.deployment(row.id))
                    ) {
                        Task { await model.revoke(row) }
                    }
                    .disabled(model.deploying != nil)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("editor-deployment-\(row.id)")
        }
    }
}

struct NavRow: View {
    let title: String
    var icon: Icon?
    var badge: String?
    var alert = false
    let selected: Bool
    var fill = ThemeColorName.selectionNav
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        Button(action: action) {
            HStack(spacing: theme.spacing(2)) {
                if let icon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                Text(title)
                    .fontWeight(selected ? .medium : .regular)
                    .foregroundStyle(theme.color(selected ? .textEmphasis : .text))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                if alert {
                    Circle().fill(theme.color(.statusWarn))
                        .frame(width: theme.spacing(2), height: theme.spacing(2)).accessibilityHidden(true)
                } else if let badge {
                    Text(badge).foregroundStyle(theme.color(.textTertiary))
                }
            }
            .font(Font(theme.font(.body)))
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h32))
            .contentShape(Rectangle())
        }
        .buttonStyle(NavStyle(theme: theme, selected: selected, hovering: hovering, selectedFill: fill))
        .onHover { hovering = $0 }
        .accessibilityValue(alert ? L("ui-cloud-attention") : badge ?? "")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
