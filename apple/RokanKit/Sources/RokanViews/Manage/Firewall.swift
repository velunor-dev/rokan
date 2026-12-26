// The forwards show without a firewall as well, because a tunnel needs none. Their list starts anew with another server,
// and brings the selected row into view when the selection changes and when the list appears; the focus goes with it
// if it was in the list.
import RokanCore
import RokanKit
import SwiftUI

struct FirewallPage: View {
    @Environment(AppModel.self) private var app
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @FocusState private var focused: HostForwardKey?
    private var theme: Theme { settings.theme }

    var body: some View {
        let state = store.firewall
        let connection = store.snapshot.connection
        let forwards = app.tunnels.forwards(connection)
        let selected = forwards.shown ? forwards.rows.first(where: \.selected)?.key : nil
        ManageToolbar {
            if let fw = state {
                PanelTabs(choices: [
                    Choice(value: false, title: L("ui-sec-rules"), identifier: "fw-rules", detail: String(fw.entries.count)),
                    Choice(value: true, title: L("ui-sec-forward"), identifier: "fw-forwards", detail: String(forwards.count), help: L("ui-tip-fw-nat"))
                ], selected: forwards.shown, moreLabel: L("ui-more"), pick: store.showForwards)
            }
        } actions: {
            if state != nil, forwards.shown {
                Button { app.tunnels.update { $0.open(connection: connection) } } label: { Label(L("ui-sec-add-forward"), icon: .plus) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.firewallBusy).accessibilityIdentifier("fw-forward-add")
            }
            if let fw = state, let kind = fw.kind {
                if !forwards.shown {
                    Button { store.ruleEditor = ruleDraft(kind: kind, old: nil) } label: { Label(L("manage-firewall-add"), icon: .plus) }
                        .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(!store.canEditFirewall)
                }
                if !forwards.shown || !fw.enabled {
                    Button(L(fw.enabled ? "ui-fw-disable" : "ui-fw-enable"), action: store.toggleFirewall)
                        .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(!fw.canSwitch || store.refused(.firewall))
                }
                RokanMenu {
                    MenuEntry.choice(title: L("ui-sec-ping"), checked: fw.pingBlocked == true,
                                     enabled: fw.pingBlocked != nil && !fw.notes.contains(.icmpBlockInversion) && store.canEditFirewall) {
                        store.requestFirewall(.ping(block: fw.pingBlocked != true))
                    }
                    let name = kind == .ufw ? "ufw" : "firewalld"
                    MenuEntry(title: L("ui-sec-service", ["name": name]), icon: ManageSection.services.symbol) { store.showFirewallService(name) }
                } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)) }
                .fixedSize().accessibilityLabel(L("ui-more"))
            }
        }
        GuardFeedback()
        if let fw = state {
            if let kind = fw.kind {
                PanelHeader {
                    StatusDot(state: fw.enabled ? .ok : .offline).accessibilityLabel(L(fw.enabled ? "ui-manage-enabled" : "ui-manage-disabled"))
                    Text(metadata(fw, kind)).rokanTooltip(fw.zone == nil ? "" : L("ui-tip-fw-zone"))
                    if !forwards.shown {
                        let policy = kind == .ufw ? L("ui-fw-policy", ["incoming": fw.incoming.map(ruleActionTitle) ?? "—", "outgoing": fw.outgoing.map(ruleActionTitle) ?? "—"])
                            : L("ui-sec-policy") + " · " + (fw.incoming.map(ruleActionTitle) ?? L("manage-firewall-default"))
                        Button(policy) { store.securitySheet = .policy }.rokanTooltip(L("ui-tip-fw-policy"))
                            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).disabled(!store.canEditFirewall)
                    }
                    Spacer(minLength: 0)
                    PackageControls(package: kind == .ufw ? .ufw : .firewalld, installer: fw.installer)
                }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            }
            if let job = store.installation, !fw.enabled || !job.installedNow {
                InstallView()
            }
            if fw.kind != nil || forwards.shown {
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            if fw.kind != nil { notes(fw) }
                            if forwards.shown {
                                HostForwards(connection: connection, view: forwards, focused: $focused)
                                if let note = forwards.note {
                                    Text(verbatim: note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).padding(theme.spacing(2))
                                }
                            } else if fw.kind != .firewalld || fw.enabled {
                                if fw.kind == .ufw {
                                    Text(L("ui-fw-order")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                                        .padding(.horizontal, theme.spacing(2))
                                }
                                FirewallRow(state: fw, entry: nil)
                                ForEach(fw.entries.indices, id: \.self) { index in
                                    FirewallRow(state: fw, entry: fw.entries[index])
                                        .disabled(!store.canEditFirewall)
                                }
                            }
                            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                                if fw.docker { Text(L("ui-fw-docker")) }
                                Text(L("ui-fw-cloud"))
                            }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).padding(theme.spacing(3))
                        }
                    }
                    .onMoveCommand { direction in
                        if let selected, let key = forwards.rows.map(\.key).neighbour(of: selected, moving: direction, vertical: true) {
                            store.selectForward(key)
                        }
                    }
                    .onChange(of: selected, initial: true) { _, key in
                        guard let key else { return }
                        proxy.scrollTo(key)
                        if focused != nil { focused = key }
                    }
                    .id(forwards.shown ? connection : nil)
                }
            } else if fw.pending == nil && fw.last == nil && store.installation == nil, let title = fw.installationText {
                ContentUnavailableView {
                    theme.emptyStateLabel(title, icon: .shield)
                } description: {
                    Text(L(fw.installer == nil ? "ui-site-no-package" : "ui-fw-missing-detail") + "\n" + L("ui-fw-cloud-note"))
                } actions: {
                    if let package = fw.installPackage, let title = fw.installTitle {
                        Button(title) { store.requestPackage(package, action: .install) }
                            .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.refused(.package(package: package)))
                    }
                }
            }
        }
    }

    private func metadata(_ fw: FirewallView, _ kind: FirewallKind) -> String {
        var parts = [store.snapshot.name, [kind == .ufw ? "ufw" : "firewalld", fw.version].filter { !$0.isEmpty }.joined(separator: " "), L("ui-package-source-system")]
        if let zone = fw.zone { parts.append(L("ui-fw-zone", ["zone": zone])) }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder private func notes(_ fw: FirewallView) -> some View {
        if !fw.enabled {
            if fw.kind == .firewalld {
                PanelBanner(title: L("ui-fw-stopped"), detail: L("ui-fw-stopped-detail"), symbol: .warning)
            } else if store.installation?.installedNow != true {
                PanelBanner(title: L("ui-fw-off"))
            }
        }
        if !fw.otherZones.isEmpty {
            PanelBanner(title: L("ui-fw-zones", ["count": String(fw.otherZones.count), "zones": fw.otherZones.joined(separator: L("list-separator"))]),
                        symbol: .warning)
        }
        ForEach(fw.notes, id: \.self) { note in
            switch note {
            case .icmpBlockInversion: PanelBanner(title: L("ui-sec-inversion"))
            case .masquerade: PanelBanner(title: L("ui-fw-masquerade"))
            case .sources: PanelBanner(title: L("ui-fw-sources"))
            case .interfaces: PanelBanner(title: L("ui-fw-interfaces"))
            case .runtimeDiffers: PanelBanner(title: L("ui-fw-differs"), detail: L("ui-fw-differs-detail"))
            case .manageBuiltins: PanelBanner(title: L("ui-fw-builtins"), detail: L("ui-fw-builtins-detail"))
            }
        }
    }
}

private struct FirewallRow: View {
    let state: FirewallView
    let entry: FirewallEntry?
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @FocusState private var focused: String?
    private var theme: Theme { settings.theme }
    private var ufw: Bool { state.kind == .ufw }

    var body: some View {
        PanelTableRow(header: entry == nil) {
            switch entry {
            case .raw(let text):
                action(L("ui-fw-raw"), .textTertiary).rokanTooltip(L("ui-tip-fw-raw"))
                Text(verbatim: text).font(Font(theme.font(.small)).monospaced()).rokanTooltip(text, when: .truncated).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(L("ui-container-readonly")).foregroundStyle(theme.color(.textTertiary))
            case .rule(let rule, let listener, let current, _):
                action(ruleActionTitle(action: rule.action), rule.action == .allow ? .text : rule.action == .limit ? .statusWarn : .textAlert)
                columns(rule, listener, current)
                HStack(spacing: theme.spacing(0)) {
                    IconButton(symbol: .pencilSimple, label: L("ui-fw-edit"), size: .inline) {
                        if let kind = state.kind { store.ruleEditor = ruleDraft(kind: kind, old: rule) }
                    }.focused($focused, equals: "edit")
                    IconButton(symbol: .trash, label: L("ui-fw-delete"), size: .inline) {
                        if let entry { store.deleteRule(entry) }
                    }.focused($focused, equals: "delete")
                }.rowActions(hovering || focused != nil)
            case nil:
                action(L("ui-fw-action"), .textTertiary)
                columns(nil, nil, false)
                Color.clear.frame(width: CGFloat(theme.metrics.h24 * 2) + theme.spacing(0))
            }
        }.onHover { hovering = $0 }
    }

    private func action(_ text: String, _ color: ThemeColorName) -> some View {
        Text(text).rokanTooltip(text, when: .truncated).frame(width: CGFloat(theme.metrics.h32 * 3), alignment: .leading)
            .foregroundStyle(theme.color(state.enabled ? color : .textTertiary))
    }

    private func columns(_ rule: RokanCore.Rule?, _ listener: String?, _ current: Bool) -> some View {
        let all = L("ui-manage-all")
        let ports = rule.map { $0.ports.isEmpty ? all : rulePorts(rule: $0) } ?? ""
        let display = rule?.label.map { "\($0) (\(ports))" } ?? ports
        let unit = CGFloat(theme.metrics.h32)
        return Group {
            cell("ui-sec-direction", rule?.direction == .out ? L("ui-sec-out") : L("ui-sec-in"))
                .frame(width: CGFloat(theme.metrics.h28 * 2), alignment: .leading)
            cell("ui-editor-port", display, mono: ports != all, muted: ports == all)
                .frame(maxWidth: ufw ? unit * 4 + theme.spacing(1) : CGFloat(theme.metrics.h40 * 5), alignment: .leading)
            cell("ui-transfers-protocol", rule?.protocol.map { $0 == .tcp ? "TCP" : "UDP" } ?? all, muted: rule?.protocol == nil)
                .frame(width: unit * 2, alignment: .leading)
            cell("ui-sec-firewall-target", rule?.source ?? L("ui-fw-any"), mono: rule?.source != nil, muted: rule?.source == nil)
                .frame(maxWidth: CGFloat(theme.metrics.h56 * 3), alignment: .leading)
            cell("ui-fw-listener", rule?.direction == .out ? "—" : listener ?? "—", mono: listener != nil, muted: listener == nil)
                .frame(maxWidth: unit * 4, alignment: .leading)
            HStack(spacing: theme.spacing(1)) {
                if current { Mark(text: L("ui-fw-current")).rokanTooltip(L("ui-tip-fw-current")) }
                if ufw { cell("ui-editor-notes", rule?.comment ?? "", muted: true) }
            }.frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func cell(_ key: String, _ value: String, mono: Bool = false, muted: Bool = false) -> some View {
        let text = entry == nil ? L(key) : value
        let listener = entry == nil && key == "ui-fw-listener"
        return Text(verbatim: text).rokanTooltip(listener ? L("ui-tip-fw-listener") : text, when: listener ? .always : .truncated)
            .truncationMode(.middle)
            .font(Font(theme.font(entry == nil ? .small : mono ? .mono : .body)))
            .foregroundStyle(theme.color(entry == nil || muted || !state.enabled ? .textTertiary : .text))
    }
}

struct GuardFeedback: View {
    var detail: String?
    @Environment(ManageStore.self) private var store

    var body: some View {
        feedback(store.firewall)
            .task(id: store.firewall?.pending?.id) {
                while !Task.isCancelled && store.firewall?.pending != nil && store.retryID == nil {
                    do { try await Task.sleep(for: .seconds(2)) } catch { return }
                    await store.refresh(periodic: true)
                }
            }
    }

    @ViewBuilder private func feedback(_ fw: FirewallView?) -> some View {
        if let summary = store.verifying {
            SecondClock { now in
                let seconds = max(0, Int(ceil(store.verifyUntil.timeIntervalSince(now))))
                PanelBanner(title: L("ui-fw-verifying") + " " + L("ui-sec-time", ["n": String(seconds)]),
                            detail: detail ?? L("ui-fw-verifying-detail", ["change": summary]), progress: true)
            }
        } else if store.retryID != nil, case .revertFailed(let reason) = fw?.last?.kind {
            let ssh = if case .ssh = fw?.last?.change { true } else { false }
            PanelBanner(title: L(ssh ? "manage-ssh-restore" : reason.isEmpty ? "ui-fw-unrestored" : "manage-firewall-revert-failed"),
                        detail: ssh ? nil : L("ui-fw-failed-detail"), alert: true,
                        buttons: [BannerButton(title: L("manage-firewall-retry")) { store.retryRevert() }]).disabled(store.refused(.revert))
            DiagnosticOutput(text: reason)
        } else if let notice = store.firewallNotice {
            let close: @MainActor () -> Void = { store.dismissFirewallNotice() }
            switch notice {
            case .failed(let issue):
                PanelBanner(title: issue.message, alert: true, dismiss: close)
                if let detail = issue.detail { DiagnosticOutput(text: detail) }
            case .reverted(let change, let others):
                PanelBanner(title: L(others ? "manage-firewall-reverted-others" : "manage-firewall-reverted"),
                            detail: L("ui-fw-reverted", ["change": store.describe(change)]), alert: true, dismiss: close)
            case .automatic(let last, let others):
                let early = if case .unconfirmed = last.kind { true } else { false }
                PanelBanner(title: L(early ? "ui-fw-unconfirmed" : "ui-fw-auto") + (others ? " " + L("ui-fw-others") : ""),
                            detail: revertTime(stamp: last.at, now: store.nowSeconds) + " · " + store.describe(last.change), dismiss: close)
            }
        }
    }
}
