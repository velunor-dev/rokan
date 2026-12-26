// DNS values remain separate even when two authorizations share a record name.
// Only the initiating session can acknowledge a challenge. Site binding uses the
// revision returned by the HTTP save, including on a retry.
import RokanCore
import RokanKit
import SwiftUI

struct CertIssue: View {
    @Bindable var job: CertOrder
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(AiStore.self) private var ai
    @Environment(\.pasteboard) private var pasteboard
    private var theme: Theme { settings.theme }
    private var manual: Bool { job.validation == .manual && !job.observing }
    private var issued: CertItem? {
        guard case .done(let id, false, _) = job.state else { return nil }
        return store.certs?.certs.first { $0.rokanID == id }
    }

    var body: some View {
        let title = L(job.site != nil ? "manage-site-create" : job.renew == nil ? "manage-issue-start" : "manage-issue-renew")
        let suffix = job.state == nil ? "" : job.names.first.map { " · " + $0 } ?? ""
        FormDialog(title: title + suffix, close: job.bindingSite ? nil : store.closeOrder, width: job.pending ? .small : .compact) {
            ViewThatFits(in: .vertical) {
                contents.fixedSize(horizontal: false, vertical: true)
                ScrollView { contents }
            }.frame(maxHeight: CGFloat(theme.metrics.h32) * 16)
        } actions: {
            actions
        }
        .dropdownHost()
        .interactiveDismissDisabled(job.bindingSite)
        .task { if job.state == nil { await ai.reload() } }
    }

    private var unsaved: String? {
        guard let id = issued?.rokanID ?? job.undeployed, store.certs?.unsaved.contains(id) == true else { return nil }
        return id
    }

    private var contents: some View {
        VStack(alignment: .leading, spacing: theme.spacing(3)) {
            if job.state == nil { form }
            else {
                let progress = job.progress(issued: issued, unsaved: unsaved != nil)
                if progress.steps.contains(where: { $0.deadline != nil }) {
                    SecondClock { StepList(steps: progress.steps, now: $0) }
                } else {
                    StepList(steps: progress.steps, now: .now)
                }
                if let failure = progress.failure {
                    PanelBanner(title: failure.title, detail: failure.detail, symbol: .warning, alert: true)
                }
                if let id = unsaved { DNSSettingsWarning(id: id) }
                if job.pending { PanelBanner(title: L("ui-issue-pending"), symbol: .warning, alert: true) }
                if let title = progress.recordsTitle {
                    Text(title)
                    records
                }
                if let message = job.message { PanelBanner(title: message, symbol: .warning, alert: true) }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var waiting: Bool {
        if case .waitingDns = job.state { return true }
        return false
    }

    private func hint(_ text: String) -> some View {
        Text(verbatim: text).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private var form: some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            hint(L("ui-cert-domains"))
            SiteText(label: L("ui-cert-domains"), text: $job.domains, height: CGFloat(theme.metrics.h24 * 2),
                     placeholder: "example.com\nwww.example.com")
            hint(L("ui-issue-domains"))
        }
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            hint(L("ui-issue-validation"))
            SegControl(labelID: "ui-issue-validation", choices: [
                Choice(value: false, title: L("ui-issue-http"), identifier: "issue-http", enabled: !job.wildcard, help: L("ui-tip-issue-http")),
                Choice(value: true, title: L("ui-issue-dns"), identifier: "issue-dns", help: L("ui-tip-issue-dns"))
            ], selected: job.dns || job.wildcard) { job.dns = $0 }
            hint(L(job.validation == nil ? "ui-issue-file-note" : manual ? "ui-issue-manual-note" : "ui-issue-cloud-note"))
        }
        if job.validation != nil { platform }
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            TextInput("ui-issue-email", text: $job.email, identifier: "issue-email", mono: true, placeholder: "ops@example.com")
            hint(L("ui-issue-email-note"))
        }
        Checkbox(isOn: $job.staging, label: L("ui-issue-staging"), identifier: "issue-staging").rokanTooltip(L("ui-tip-issue-staging"))
        if !job.domains.isEmpty, let problem = job.problem {
            ErrorText(text: problem)
        }
    }

    private var platform: some View {
        let options = ai.secrets.filter { $0.platform == .cloudflare }.flatMap { secret -> [Choice<String>] in
            let token = "CLOUDFLARE_API_TOKEN"
            return (secret.vars.contains(token) ? [token] : secret.vars).map { variable in
                let value = secret.id + "/" + variable
                return Choice(value: value, title: "Cloudflare · " + secret.name, identifier: "issue-" + value, detail: variable)
            }
        } + [Choice(value: "", title: L("ui-issue-manual"), identifier: "issue-manual")]
        let selected: String = switch job.provider {
        case .manual: ""
        case .cloudflare(let id, let variable): id + "/" + variable
        }
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            hint(L("ui-issue-platform"))
            Dropdown(titleID: "ui-issue-platform", identifier: "issue-platform", choices: options,
                     selected: selected, fills: true) { value in
                let parts = value.split(separator: "/", maxSplits: 1)
                job.provider = parts.count == 2 ? .cloudflare(secret: String(parts[0]), variable: String(parts[1])) : .manual
            }.rokanTooltip(L("ui-tip-issue-platform"))
        }
    }

    private var records: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                hint(L("ui-site-type")).frame(width: CGFloat(theme.metrics.h56), alignment: .leading)
                hint(L("ui-issue-name-value"))
            }.padding(theme.spacing(2))
            ForEach(job.records.indices, id: \.self) { i in
                let row = job.records[i]
                Divider()
                HStack(alignment: .top) {
                    Text("TXT").frame(width: CGFloat(theme.metrics.h56), alignment: .leading)
                    VStack(spacing: theme.spacing(1)) {
                        copyField(row.name, label: L("ui-issue-copy-name", ["index": String(i + 1)]))
                        copyField(row.value, label: L("ui-issue-copy", ["name": row.name, "index": String(i + 1)]))
                    }
                }.font(Font(theme.font(.mono))).padding(theme.spacing(2))
            }
        }.overlay(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)).stroke(theme.color(.hairline)))
    }

    private func copyField(_ text: String, label: String) -> some View {
        HStack(alignment: .top) {
            Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
            IconButton(symbol: .copy, label: label, size: .inline) { pasteboard.copy(text) }
        }
    }

    private func secondary(_ key: String, action: @escaping () -> Void) -> some View {
        Button(L(key), action: action).buttonStyle(RokanButtonStyle(kind: .secondary)).fixedSize()
    }

    private func primary(_ key: String, action: @escaping () -> Void) -> some View {
        Button(L(key), action: action).buttonStyle(RokanButtonStyle(kind: .primary)).fixedSize()
            .keyboardShortcut(.defaultAction)
    }

    @ViewBuilder private var actions: some View {
        if job.state == nil {
            Link(L("ui-issue-terms"), destination: URL(string: "https://letsencrypt.org/repository/")!)
                .font(Font(theme.font(.small))).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            secondary("ui-cancel", action: store.closeOrder)
            primary("ui-issue-apply") { store.startOrder(job) }
                .disabled(job.problem != nil || store.refused(.issue(staging: job.staging))).accessibilityIdentifier("issue-submit")
        } else if job.conflict {
            if let detail = store.siteDetail, detail.settings.name == job.site?.name {
                secondary("ui-issue-site-edit") { store.closeOrder(); store.editSite(detail) }
            }
            primary("ui-close", action: store.closeOrder)
        } else if job.finished {
            if job.undeployed != nil {
                secondary("ui-close", action: store.closeOrder)
                primary(job.retryKey) { store.retryDeployment(job) }.disabled(store.refused(.issue(staging: false)))
            } else if case .done(_, let staging, _) = job.state {
                if staging && !job.observing {
                    secondary("ui-close", action: store.closeOrder)
                    primary("ui-issue-production") { store.startOrder(job, production: true) }.disabled(store.refused(.issue(staging: false)))
                } else { primary("ui-done", action: store.closeOrder) }
            } else {
                if job.site != nil { hint(L("ui-issue-site-failed")); Spacer(minLength: 0) }
                secondary("ui-close", action: store.closeOrder)
                if !job.observing {
                    let revises = job.site == nil && job.renew == nil
                    primary("ui-issue-retry") {
                        if revises { store.reviseOrder(job) } else { store.startOrder(job) }
                    }.disabled(!revises && store.refused(.issue(staging: job.staging)))
                }
            }
        } else if waiting && !job.observing {
            secondary("ui-issue-cancel") { store.continueOrder(job, abort: true) }
            Spacer(minLength: 0)
            if job.pending {
                secondary("ui-issue-force") { store.continueOrder(job, force: true) }
            }
            if !manual { secondary("ui-container-background") { store.setOrderVisible(job, false) } }
            if manual || job.pending || job.checking {
                primary(job.pending ? "ui-issue-wait" : "ui-issue-continue") { store.continueOrder(job) }
                    .disabled(job.checking)
            }
        } else {
            if job.state == .idle { secondary("ui-close", action: store.closeOrder) }
            else { secondary("ui-container-background") { store.setOrderVisible(job, false) } }
        }
    }
}
