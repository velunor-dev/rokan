import RokanCore
import RokanKit
import SwiftUI

struct SecurityDialog: View {
    let sheet: RokanCore.SecuritySheet
    @Environment(ManageStore.self) private var store
    @State private var removeRule = true

    private func close() { store.securitySheet = nil }

    @ViewBuilder var body: some View {
        switch sheet {
        case .epel, .remove:
            if let text = store.securityConfirmation {
                ConfirmDialog(title: text.title, description: text.message, action: text.action,
                              danger: sheet != .epel, identifier: sheet == .epel ? "sec-epel" : "sec-remove", cancel: close,
                              confirm: {
                                  guard store.securitySheet == sheet else { return }
                                  if case .remove(let address) = sheet { store.removeAllow(address) }
                                  else { store.installSecurity(epel: true) }
                              })
            }
        case .ssh(let initial):
            if let current = store.security?.ssh?.effective, let link = store.link {
                SshEditor(current: current, link: link, draft: SshDraft(ports: initial.ports.map(String.init).joined(separator: ", "), password: initial.password, pubkey: initial.pubkey, root: initial.root))
            }
        case .closePort:
            if let pair = store.migration, let change = store.closeOld(removeRule: true) {
                let old = ["port": String(pair.old)]
                FormDialog(title: L("manage-ssh-settings"), close: close, width: .compact) {
                    PanelBanner(title: L("ui-sec-ready", ["port": String(pair.new)]), detail: L("ui-sec-old", old), symbol: .check)
                    if !change.close.isEmpty {
                        Checkbox(isOn: $removeRule, label: L("ui-sec-remove-rule", old), identifier: "sec-remove-rule")
                    }
                } actions: {
                    Spacer()
                    Button(L("ui-sec-later"), action: close).buttonStyle(RokanButtonStyle(kind: .secondary))
                    Button(L("ui-sec-close-old", old)) {
                        if let change = store.closeOld(removeRule: removeRule) { store.applySSH(change) }
                    }.buttonStyle(RokanButtonStyle(kind: .primary)).disabled(store.refused(.ssh))
                }
            }
        case .report(let title, let detail), .diagnostic(let title, let detail, _):
            FormDialog(title: L("manage-ssh-settings"), close: close) {
                PanelBanner(title: title, alert: true)
                if case .diagnostic(_, _, let overridden) = sheet {
                    if overridden {
                        Text(L("ui-sec-overridden"))
                        PanelOutput(text: detail)
                    } else { DiagnosticOutput(text: detail) }
                } else { Text(verbatim: detail).textSelection(.enabled) }
            } actions: {
                Spacer()
                Button(L("ui-close"), action: close).keyboardShortcut(.defaultAction).buttonStyle(RokanButtonStyle(kind: .primary))
            }
        case .logins: LoginDialog()
        case .ban(let address): AddressForm(address: address, ban: true)
        case .allow: AddressForm(address: "", ban: false)
        case .jail(let rule):
            if let settings = rule.settings { JailEditor(rule: rule, values: settings).dropdownHost() }
        case .policy:
            if let view = store.firewall { PolicyEditor(view: view) }
        }
    }
}

private struct SshEditor: View {
    let current: SshSettings
    let link: SshLink
    @State var draft: SshDraft
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let check = checkSsh(draft: draft, current: current, link: link, firewall: store.firewall?.enabled == true)
        let change = check.change
        let problem = check.problem
        let theme = settings.theme
        FormDialog(title: L("manage-ssh-settings"), close: { store.securitySheet = nil }, width: .compact) {
            VStack(alignment: .leading) {
                TextInput("ui-editor-port", text: $draft.ports, identifier: "sec-ports", mono: true,
                          error: change == nil ? L("ui-sec-port-error") : nil)
                Text(L("ui-sec-port-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            }
            HStack {
                VStack(alignment: .leading) {
                    Text(L("ui-sec-password"))
                    Text(L("ui-sec-kbd")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(L("ui-tip-kbd"))
                }
                Spacer()
                Toggle(L("ui-sec-password"), isOn: $draft.password).toggleStyle(RokanToggle())
            }
            HStack {
                Text(L("ui-sec-key"))
                Spacer()
                Toggle(L("ui-sec-key"), isOn: $draft.pubkey).toggleStyle(RokanToggle())
            }
            VStack(alignment: .leading) {
                Text(L("ui-sec-root"))
                SegControl(labelID: "ui-sec-root", choices: [RootLogin.yes, .prohibitPassword, .no].map {
                    Choice(value: $0, title: rootLoginTitle(login: $0), identifier: "root-\($0)", help: $0 == .prohibitPassword ? L("ui-tip-root-keys") : nil)
                }, selected: draft.root) { draft.root = $0 }
            }
            if let problem { ErrorText(text: problem) }
            else if !draft.password || !draft.pubkey || draft.root != current.root {
                Text(L("ui-sec-ssh-changes")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.statusWarn))
            }
        } actions: {
            Text(L("ui-fw-verify-hint")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            SecurityActions(title: L("ui-sec-apply"), invalid: change == nil || problem != nil || store.refused(.ssh)) {
                if let change { store.applySSH(change) }
            }
        }
    }
}

private struct SecurityActions: View {
    let title: String
    let invalid: Bool
    let perform: @MainActor () -> Void
    @Environment(ManageStore.self) private var store

    var body: some View {
        Button(L("ui-cancel")) { store.securitySheet = nil }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
        Button(title, action: perform)
            .buttonStyle(RokanButtonStyle(kind: .primary)).disabled(invalid)
    }
}

private struct AddressForm: View {
    @State var address: String
    let ban: Bool
    @State private var hours: UInt8 = 1
    @Environment(ManageStore.self) private var store

    var body: some View {
        let check = store.checkAddress(address, ban: ban)
        let issue = store.issue.flatMap { $0.action.isEmpty ? nil : $0.message }
        FormDialog(title: L(ban ? "ui-sec-manual" : "ui-sec-allow"), close: { store.securitySheet = nil }, width: .compact) {
            TextInput("ui-sec-range", text: $address, identifier: "sec-address", mono: true, error: check.problem ?? issue, focusOnAppear: true)
                .onChange(of: address) { store.issue = nil }
            if ban {
                Text(L("ui-sec-ban-duration"))
                SegControl(labelID: "ui-sec-ban-duration", choices: [UInt8(1), 24].map {
                    Choice(value: $0, title: securityDuration(seconds: UInt32($0) * 3600), identifier: "ban-\($0)")
                }, selected: hours) { hours = $0 }
                Text(L("ui-sec-ban-hint"))
            }
        } actions: {
            Spacer()
            SecurityActions(title: L(ban ? "ui-sec-ban" : "ui-fw-add"), invalid: !check.valid || store.refused(.security)) {
                if ban { store.ban(check.address, hours: hours) }
                else { store.addAllow(check.address) }
            }
        }
    }
}

struct BanFields: View {
    @Binding var values: SiteBan
    var error: String?

    var body: some View {
        HStack(alignment: .top) {
            TextInput("ui-sec-attempts", text: Binding(get: { values.maxretry == 0 ? "" : String(values.maxretry) },
                      set: { values.maxretry = UInt32($0) ?? 0 }), identifier: "sec-attempts", error: error)
            duration("ui-sec-window", $values.findtime)
            duration("ui-sec-duration", $values.bantime)
        }
    }

    private func duration(_ key: String, _ seconds: Binding<UInt32>) -> some View {
        VStack(alignment: .leading) {
            Text(L(key))
            Dropdown(titleID: key, identifier: key, choices: banDurations(current: seconds.wrappedValue).map {
                Choice(value: String($0.seconds), title: $0.title, identifier: "\(key)-\($0.seconds)")
            }, selected: String(seconds.wrappedValue)) { if let value = UInt32($0) { seconds.wrappedValue = value } }
        }
    }
}

private struct JailEditor: View {
    let rule: JailInfo
    @State var values: SiteBan
    @Environment(ManageStore.self) private var store

    var body: some View {
        FormDialog(title: L("ui-sec-rule-edit") + " · " + rule.name, close: { store.securitySheet = nil }, width: .compact) {
            BanFields(values: $values)
            Text(L("ui-sec-rule-note"))
            if let issue = store.issue { PanelBanner(title: issue.message, alert: true) }
        } actions: {
            Spacer()
            SecurityActions(title: L("ui-save"), invalid: values.maxretry == 0 || store.refused(.security)) {
                store.jail(rule, settings: values, enabled: rule.enabled)
            }
        }
    }
}

private struct LoginDialog: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        FormDialog(title: L("ui-sec-logins"), close: { store.securitySheet = nil }) {
            if let failure = store.loginFailure {
                PanelBanner(title: failure.message, alert: true)
                if let detail = failure.detail { DiagnosticOutput(text: detail) }
            } else if let log = store.logins {
                if log.days.allSatisfy({ $0.ok == 0 && $0.failed == 0 }) && log.recent.isEmpty && log.attackers.isEmpty {
                    if let warning = loginsWarning(logins: log) { PanelBanner(title: warning) }
                    Text(L("ui-sec-empty"))
                } else {
                    ScrollView {
                        VStack(alignment: .leading, spacing: theme.spacing(1)) {
                            if let warning = loginsWarning(logins: log) { PanelBanner(title: warning) }
                            chart(log.days)
                            Divider().padding(.vertical, theme.spacing(3))
                            Text(L("ui-sec-attackers")).bold()
                            ForEach(log.attackers, id: \.address) { row in
                                PanelTableRow {
                                    Text(verbatim: row.address).monospaced().textSelection(.enabled)
                                    Text(L("ui-sec-last", ["n": row.failed.formatted(.number.locale(Labels.shared.locale)), "time": manageTime(stamp: row.last)]))
                                    Spacer()
                                    if row.banned { Text(L("ui-sec-banned")) }
                                    else if store.bannableAttackers.contains(row.address) {
                                        Button(L("ui-sec-ban")) { store.securitySheet = .ban(address: row.address) }
                                            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                                    }
                                }
                            }
                            Divider().padding(.vertical, theme.spacing(3))
                            Text(L("ui-sec-recent")).bold()
                            ForEach(log.recent.indices, id: \.self) { i in
                                let row = log.recent[i]
                                ListRow(text: row.user + " · " + row.address,
                                        meta: L(row.method == .publickey ? "ui-sec-key" : row.method == .password ? "ui-auth-password" : "ui-sec-kbd-method")
                                            + " · " + manageTime(stamp: row.at))
                            }
                        }
                    }.frame(maxHeight: CGFloat(theme.metrics.h32 * 16)).fixedSize(horizontal: false, vertical: true)
                }
            } else {
                HStack {
                    Spinner()
                    Text(L("ui-sec-loading"))
                }
            }
        } actions: {
            Text(L("ui-sec-journal")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button(L("ui-close")) { store.securitySheet = nil }.buttonStyle(RokanButtonStyle(kind: .primary))
        }
    }

    @ViewBuilder private func chart(_ days: [DayCount]) -> some View {
        let peak = CGFloat(max(1, days.map { $0.ok + $0.failed }.max() ?? 0))
        HStack {
            Text(L("ui-sec-ok", ["n": days.reduce(0) { $0 + $1.ok }.formatted(.number.locale(Labels.shared.locale))])).foregroundStyle(theme.color(.statusOk))
            Text(L("ui-sec-fail", ["n": days.reduce(0) { $0 + $1.failed }.formatted(.number.locale(Labels.shared.locale))])).foregroundStyle(theme.color(.textAlert))
        }
        HStack(alignment: .bottom) {
            ForEach(days, id: \.day) { day in
                let label = [day.day, L("ui-sec-ok", ["n": day.ok.formatted(.number.locale(Labels.shared.locale))]), L("ui-sec-fail", ["n": day.failed.formatted(.number.locale(Labels.shared.locale))])].joined(separator: " · ")
                VStack(spacing: 0) {
                    theme.color(.statusOk).frame(height: day.ok == 0 ? 0 : max(2, 80 * CGFloat(day.ok) / peak))
                    theme.color(.textAlert).opacity(0.75).frame(height: 80 * CGFloat(day.failed) / peak)
                    Text(day.day.suffix(5)).font(Font(theme.font(.small)))
                }
                .frame(maxWidth: .infinity).rokanTooltip(label).accessibilityElement(children: .ignore).accessibilityLabel(label)
            }
        }
    }
}
