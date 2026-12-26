import RokanCore
import RokanKit
import SwiftUI

struct FirewallEditor: View {
    @State var draft: RuleDraft
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let adding = draft.old == nil
        let check = checkRule(draft: draft, previous: draft.action)
        let change = check.change
        FormDialog(title: L(adding ? "manage-firewall-add" : "manage-firewall-replace"),
                   close: { store.ruleEditor = nil }, width: .small) {
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                caption("ui-sec-direction")
                SegControl(labelID: "ui-sec-direction", choices: [
                    Choice(value: Direction.in, title: L("manage-firewall-in"), identifier: "fw-in"),
                    Choice(value: .out, title: L("manage-firewall-out"), identifier: "fw-out", enabled: store.firewall?.outbound == true)
                ], selected: draft.direction) { draft.direction = $0; draft = checkRule(draft: draft, previous: draft.action).draft }.rokanTooltip(L("ui-tip-fw-direction"))
                if store.firewall?.outbound == false { caption("ui-sec-unsupported") }
                if draft.direction == .out && draft.kind == .firewalld { caption("ui-sec-reload") }
                caption("ui-fw-action")
                SegControl(labelID: "ui-fw-action", choices: check.actions.map {
                    Choice(value: $0, title: ruleActionTitle(action: $0), identifier: "fw-action-\($0)", help: ruleActionHelp(action: $0))
                }, selected: draft.action) {
                    let previous = draft.action
                    draft.action = $0
                    draft = checkRule(draft: draft, previous: previous).draft
                }
            }
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    TextInput("ui-editor-port", text: $draft.ports, identifier: "fw-ports", mono: true,
                              error: check.portError, placeholder: L("ui-fw-port-empty"), focusOnAppear: true)
                    if check.portError == nil { caption("ui-fw-port-hint") }
                }
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    caption("ui-transfers-protocol")
                    SegControl<RuleProtocol?>(labelID: "ui-transfers-protocol", choices: [
                        Choice(value: .tcp, title: "TCP", identifier: "fw-tcp"),
                        Choice(value: .udp, title: "UDP", identifier: "fw-udp"),
                        Choice(value: nil, title: L("ui-manage-all"), identifier: "fw-any")
                    ], selected: draft.proto) { draft.proto = $0 }.fixedSize()
                }
            }
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                TextInput(draft.direction == .out ? "ui-sec-target" : "ui-fw-source", text: $draft.source, identifier: "fw-source", mono: true,
                          error: check.sourceError, placeholder: L(draft.direction == .out ? "ui-fw-any" : "ui-fw-source-empty"))
                if check.sourceError == nil { caption(draft.direction == .out ? "ui-sec-range" : "ui-fw-source-hint") }
            }
            if check.position {
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    caption("ui-fw-position")
                    SegControl(labelID: "ui-fw-position", choices: [
                        Choice(value: true, title: L("ui-fw-first"), identifier: "fw-first"),
                        Choice(value: false, title: L("ui-fw-last"), identifier: "fw-last")
                    ], selected: draft.first) { draft.first = $0 }
                    caption(adding ? "ui-fw-position-hint" : "ui-fw-edit-hint")
                }
                TextInput("ui-editor-notes", text: $draft.comment, identifier: "fw-comment",
                          error: check.commentError, placeholder: L("ui-fw-optional"))
            }
        } actions: {
            caption("ui-fw-verify-hint")
            Spacer(minLength: 0)
            Button(L("ui-cancel")) { store.ruleEditor = nil }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L(adding ? "ui-fw-add" : "ui-save")) {
                store.submitRule(draft)
            }.buttonStyle(RokanButtonStyle(kind: .primary))
                .disabled(change == nil || !store.canEditFirewall)
        }
    }

    private func caption(_ key: String) -> some View {
        Text(L(key)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
    }
}

struct FirewallConfirm: View {
    let request: FirewallQuestion
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var allowSsh = true

    var body: some View {
        ConfirmDialog(title: request.text.title, description: request.text.message, action: request.text.action,
                      danger: request.danger, identifier: "fw-confirm", detail: detail,
                      cancel: { store.answerFirewall(request, accept: false) },
                      confirm: { store.answerFirewall(request, accept: true, allowSsh: allowSsh) })
    }

    private var detail: AnyView? {
        if case .enable = request.change, let port = store.firewall?.allowPort {
            return AnyView(Checkbox(isOn: $allowSsh, label: L("ui-fw-allow-ssh", ["port": String(port)]), identifier: "fw-allow-ssh"))
        }
        return request.warning.map { AnyView(Label($0, icon: .warning).foregroundStyle(settings.theme.color(.statusWarn))) }
    }
}

struct PolicyEditor: View {
    let view: FirewallView
    @State private var change: FirewallChange?
    @Environment(ManageStore.self) private var store

    var body: some View {
        FormDialog(title: L("ui-sec-policy"), close: { store.securitySheet = nil }, width: .compact) {
            ForEach(policyRows(view: view), id: \.direction) { row($0) }
            if view.kind == .ufw {
                Text(L("ui-sec-dns"))
            } else {
                PanelBanner(title: L("ui-sec-reload"), alert: view.notes.contains(.runtimeDiffers))
            }
        } actions: {
            Spacer()
            Button(L("ui-cancel")) { store.securitySheet = nil }.buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-sec-apply")) { if let change { store.requestFirewall(change) } }
                .buttonStyle(RokanButtonStyle(kind: .primary)).disabled(change == nil || !store.canEditFirewall)
        }
    }

    private func row(_ row: PolicyRow) -> some View {
        let direction = row.direction
        let selected: PolicyAction? = if case .policy(direction, let action) = change { action } else { row.current }
        return VStack(alignment: .leading) {
            Text(row.title)
            SegControl(labelID: direction == .in ? "manage-firewall-in" : "manage-firewall-out", choices: row.choices.map {
                Choice(value: Optional($0.action), title: $0.title, identifier: "policy-\(direction)-\($0.action)")
            }, selected: selected) { value in
                change = value == row.current ? nil : value.map { .policy(direction: direction, action: $0) }
            }
        }
    }
}
