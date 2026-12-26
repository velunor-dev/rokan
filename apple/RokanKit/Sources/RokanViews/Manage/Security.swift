import RokanCore
import RokanKit
import SwiftUI

struct AddedAddress: View {
    @Environment(ManageStore.self) private var store

    var body: some View {
        if let address = store.addedSelf {
            PanelBanner(title: L("ui-sec-added", ["address": address]), detail: L("ui-sec-nat"),
                        buttons: [BannerButton(title: L("ui-sec-undo")) { store.removeAllow(address) }]).disabled(store.refused(.security))
        }
    }
}

struct SecurityPage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var search = ""
    private var theme: Theme { settings.theme }

    var body: some View {
        ManageToolbar {} actions: {}
        if let state = store.security {
            PanelHeader {
                Text(metadata(state)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                Spacer()
            }
        }
        GuardFeedback()
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if let state = store.security {
                    if let ssh = state.ssh { sshSection(ssh) }
                    else { PanelBanner(title: L("ui-sec-no-ssh")) }
                }
                InstallView()
                if let state = store.security, store.installation == nil || store.installation?.checking == true || store.installation?.done != nil {
                    fail2ban(state.fail2ban).disabled(store.refused(.security))
                }
            }
        }
    }

    private func metadata(_ state: SecurityState) -> String {
        var parts = [store.snapshot.name]
        switch state.fail2ban {
        case .ready(_, let running, _, _, let count):
            parts.append(L(running ? "ui-sec-running" : "ui-sec-stopped"))
            if running { parts.append(L("ui-sec-count", ["n": String(store.bans?.total ?? count)])) }
        case .tooOld, .missing: break
        }
        return parts.joined(separator: " · ")
    }

    private func heading<Actions: View>(_ title: String, _ meta: String = "", @ViewBuilder actions: @escaping () -> Actions) -> some View {
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Text(title).font(Font(theme.font(.title))).accessibilityAddTraits(.isHeader)
            Text(meta).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            actions()
        }.buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
    }

    @ViewBuilder private func packageHeading(_ version: String) -> some View {
        let package = Package.fail2ban(epel: false)
        heading("fail2ban", [version, L("ui-package-source-system")].filter { !$0.isEmpty }.joined(separator: " · ")) {
            PackageControls(package: package, installer: store.security?.installer)
        }
        if store.packageCheck(package)?.version.available != nil {
            Text(L("ui-package-fail2ban-restart")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .padding(.horizontal, theme.spacing(3))
        }
    }

    @ViewBuilder private func sshSection(_ ssh: SshState) -> some View {
        if ssh.socket != .none { PanelBanner(title: L("ui-sec-socket"), detail: L("ui-sec-socket-detail")) }
        if ssh.matches { PanelBanner(title: L("ui-sec-matches")).rokanTooltip(L("ui-tip-sshd-match")) }
        if let notice = store.sshNotice { PanelBanner(title: notice, dismiss: { store.dismissSSHNotice() }) }
        if let pair = store.migration {
            let ready = store.link?.port == pair.new
            PanelBanner(title: L(ready ? "ui-sec-ready" : "ui-sec-switch", ["port": String(pair.new)]),
                        detail: L("ui-sec-old", ["port": String(pair.old)]),
                        buttons: ready ? [BannerButton(title: L("ui-sec-close-old", ["port": String(pair.old)])) { store.securitySheet = .closePort }] : [])
                .disabled(store.refused(.ssh))
        }
        heading("SSH", L("ui-sec-ssh")) {
            Button { store.showLogins() } label: { Label(L("ui-sec-logs"), icon: .article) }
            Button { store.securitySheet = .ssh(initial: ssh.effective) } label: { Label(L("ui-sec-edit"), icon: .pencilSimple) }.disabled(store.link == nil || store.refused(.ssh))
        }
        let current = ssh.effective
        HStack(spacing: theme.spacing(4)) {
            value("ui-editor-port", current.ports.map(String.init).joined(separator: ", "))
            value("ui-sec-password", L(current.password ? "ui-site-on" : "ui-site-off"))
            if current.password != ssh.kbdInteractive {
                value("ui-sec-kbd-method", L(ssh.kbdInteractive ? "ui-site-on" : "ui-site-off")).rokanTooltip(L("ui-tip-kbd"))
            }
            value("ui-sec-key", L(current.pubkey ? "ui-site-on" : "ui-site-off"))
            value("ui-sec-root", rootLoginTitle(login: current.root)).rokanTooltip(current.root == .prohibitPassword ? L("ui-tip-root-keys") : "")
        }.padding(theme.spacing(2))
    }

    private func value(_ key: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            Text(L(key)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Text(verbatim: text).textSelection(.enabled)
        }
    }

    @ViewBuilder private func fail2ban(_ state: Fail2banState) -> some View {
        switch state {
        case .missing(let need):
            if store.installation == nil {
                heading("fail2ban", L("ui-sec-missing")) {}
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    Text(L(need == .unsupported ? "ui-sec-rhel" : need == .available ? "ui-sec-epel-note" : "ui-sec-install-note"))
                        .foregroundStyle(theme.color(.textTertiary)).frame(maxWidth: CGFloat(theme.metrics.h40 * 10), alignment: .leading)
                    Button {
                        switch need {
                        case .available: store.securitySheet = .epel
                        case .unsupported: Task { await store.refresh() }
                        case .none: store.installSecurity(epel: false)
                        }
                    } label: {
                        if need == .unsupported { Label(L("ui-hosts-refresh"), icon: .arrowClockwise) }
                        else { Text(L(need == .available ? "ui-sec-epel" : "manage-security-install")) }
                    }.buttonStyle(RokanButtonStyle(kind: need == .unsupported ? .secondary : .primary))
                        .disabled(need != .unsupported && store.refused(.package(package: .fail2ban(epel: need == .available))))
                }.padding(theme.spacing(3))
            }
        case .tooOld(let version):
            packageHeading(version)
            PanelBanner(title: L("ui-sec-old-version"))
        case .ready(let version, let running, _, let addresses, _):
            packageHeading(version)
            AddedAddress()
            if !running { PanelBanner(title: L("ui-sec-not-running")) }
            let manualTitle = L("ui-sec-manual")
            ruleRow(nil, manualTitle)
            ForEach(store.securityRules, id: \.name) { rule in ruleRow(rule, manualTitle).disabled(!running) }
            heading(L("ui-sec-bans"), store.bans.map { L("ui-sec-count", ["n": String($0.total)]) } ?? "") {
                ManageSearch(key: "ui-sec-search", text: $search).frame(width: CGFloat(theme.metrics.h44 * 4))
                Button { store.securitySheet = .ban(address: "") } label: { Label(L("ui-sec-add-ban"), icon: .plus) }
                    .disabled(!running || store.link == nil)
            }
            if let list = store.bans {
                if list.truncated { PanelBanner(title: L("ui-sec-partial", ["n": String(list.total)])) }
                let rows = list.bans.filter { search.isEmpty || textMatches(haystack: $0.address, query: search) }
                if rows.isEmpty {
                    ContentUnavailableView {
                        theme.emptyStateLabel(search.isEmpty ? L("ui-sec-count", ["n": "0"]) : L("ui-search-empty"), icon: .listBullets)
                    }
                    .frame(height: CGFloat(theme.metrics.h32 * 3))
                } else {
                    banRow(nil, manualTitle)
                    ForEach(rows, id: \.address) { banRow($0, manualTitle) }
                }
            }
            heading(L("ui-sec-allow"), L("ui-sec-all")) {
                Button { store.securitySheet = .allow } label: { Label(L("ui-sec-add"), icon: .plus) }.disabled(!running)
            }.rokanTooltip(L("ui-tip-jail-allow"))
            ForEach(addresses, id: \.self) { address in
                PanelTableRow {
                    Text(verbatim: address).monospaced().textSelection(.enabled)
                    if store.clientRanges.contains(address) { Mark(text: L("ui-fw-current")) }
                    Spacer()
                    IconButton(symbol: .trash, label: L("ui-delete") + " " + address, size: .inline) {
                        store.removeAllow(address)
                    }.disabled(!running || store.link == nil)
                }
            }
            Text(L("ui-sec-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).padding(theme.spacing(2))
        }
    }

    private func source(_ kind: JailKind) -> String {
        switch kind {
        case .sshd: "SSH"
        case .manual: L("ui-sec-manual")
        case .recidive: L("ui-sec-repeat")
        case .site(let name): L("ui-sec-site", ["name": name])
        case .other: L("ui-sec-other")
        }
    }

    private func cell(_ text: String, _ width: CGFloat, _ help: String? = nil) -> some View {
        Text(verbatim: text).rokanTooltip(help ?? text, when: help == nil ? .truncated : .always)
            .frame(width: width, alignment: .leading)
    }

    private func ruleRow(_ rule: JailInfo?, _ manualTitle: String) -> some View {
        let params = rule?.settings
        let manual = rule?.kind == .manual
        let duration = manual ? securityDuration(seconds: 3600) + " / " + securityDuration(seconds: 86400) : params.map { securityDuration(seconds: $0.bantime) } ?? "—"
        return PanelTableRow(header: rule == nil) {
            cell(rule.map { store.ruleName($0.name, manual: manualTitle) } ?? L("ui-sec-name"), 134)
            let src = rule.map { source($0.kind) } ?? L("ui-manage-source")
            let help: String? = switch rule?.kind {
            case nil: L("ui-tip-jail-source")
            case .manual: L("ui-tip-jail-manual")
            case .recidive: L("ui-tip-jail-recidive")
            default: nil
            }
            Text(src).rokanTooltip(help ?? src, when: help == nil ? .truncated : .always).frame(maxWidth: .infinity, alignment: .leading)
            cell(rule == nil ? L("ui-sec-attempts") : params.map { String($0.maxretry) } ?? "—", 60, rule == nil ? L("ui-tip-jail-attempts") : nil)
            cell(rule == nil ? L("ui-sec-window") : params.map { securityDuration(seconds: $0.findtime) } ?? "—", 72, rule == nil ? L("ui-tip-jail-window") : nil)
            cell(rule == nil ? L("ui-sec-duration") : duration, 100, rule == nil ? L("ui-tip-jail-duration") : nil)
            cell(rule.map { String($0.banned) } ?? L("ui-sec-active"), 64)
            HStack {
                if let rule, rule.managed, rule.kind == .sshd || rule.kind == .recidive, let params {
                    Toggle(L("ui-sec-enabled") + " " + rule.name, isOn: Binding(get: { rule.enabled }, set: {
                        store.jail(rule, settings: params, enabled: $0)
                    }))
                    .toggleStyle(RokanToggle())
                    Spacer()
                    IconButton(symbol: .pencilSimple, label: L("ui-sec-rule-edit") + " " + rule.name, size: .inline) { store.securitySheet = .jail(rule: rule) }
                } else if let rule {
                    Text(L(rule.enabled ? "ui-manage-enabled" : "ui-manage-disabled")).rokanTooltip(L("ui-tip-jail-readonly"))
                } else { Text(L("ui-sec-enabled")) }
            }.frame(width: CGFloat(theme.metrics.h44 * 2), alignment: .leading)
        }
    }

    private func banRow(_ ban: Ban?, _ manualTitle: String) -> some View {
        PanelTableRow(header: ban == nil) {
            cell(ban?.address ?? L("ui-sec-address"), 170).textSelection(.enabled)
            if let ban, store.clientRanges.contains(ban.address) { Mark(text: L("ui-fw-current")) }
            if ban?.inNginx == true { Mark(text: L("ui-sec-nginx")).rokanTooltip(L("ui-sec-web-proxy")) }
            let names = ban.map { row in
                row.rules.reduce(into: [String]()) { names, rule in
                    let name = store.ruleName(rule, manual: manualTitle)
                    if !names.contains(name) { names.append(name) }
                }.joined(separator: ", ")
            } ?? L("ui-sec-rules")
            Text(names).rokanTooltip(names, when: .truncated).frame(maxWidth: .infinity, alignment: .leading)
            cell(ban.map { manageTime(stamp: $0.at) } ?? L("ui-sec-at"), 126)
            if let ban {
                TimelineView(.periodic(from: .now, by: 60)) { _ in
                    let now = store.now.timeIntervalSince1970
                    cell(ban.until.map { securityDuration(seconds: UInt32(clamping: Int(max(0, Double($0) - now)))) } ?? L("ui-sec-permanent"), 96)
                }
                Button(L("ui-sec-unban")) { store.unban(ban.address) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).frame(width: CGFloat(theme.metrics.h40 + theme.metrics.h28))
            } else {
                cell(L("ui-sec-left"), 96)
                Color.clear.frame(width: CGFloat(theme.metrics.h40 + theme.metrics.h28))
            }
        }
    }
}
