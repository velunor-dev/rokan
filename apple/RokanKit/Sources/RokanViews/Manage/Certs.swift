import RokanCore
import RokanKit
import SwiftUI

struct DNSSettingsWarning: View {
    @Environment(ManageStore.self) private var store
    let id: String

    var body: some View {
        PanelBanner(title: L("ui-issue-unsaved"), detail: store.certs?.certs.first { $0.rokanID == id }.map(certPrimaryName)
                    ?? store.undeployed[id]?.names.first, alert: true,
                    buttons: [BannerButton(title: L("ui-issue-save-retry")) { store.retryDNS(id) }]).disabled(store.refused(.dns(cert: id)))
    }
}

extension CertItem {
    var color: ThemeColorName { status == .ok ? .text : certDot(cert: self) == .warn ? .statusWarn : .textAlert }
}

struct CertsPage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let view = store.certs
        let pane = store.certPane
        ManageToolbar {
            SegControl(labelID: "ui-panel-filter", choices: [
                Choice(value: false, title: L("ui-manage-all"), identifier: "cert-all", detail: String(view?.certs.count ?? 0)),
                Choice(value: true, title: L("ui-cert-attention"), identifier: "cert-attention", detail: String(view?.attention ?? 0))
            ], selected: pane.attention, size: .compact) { store.filterCerts(attention: $0, query: pane.query) }.fixedSize()
        } actions: {
            ManageSearch(key: "ui-cert-search", text: Binding(get: { pane.query }, set: { store.filterCerts(attention: pane.attention, query: $0) }))
            ViewThatFits(in: .horizontal) {
                HStack(spacing: theme.spacing(1)) { buttons }.fixedSize()
                HStack(spacing: theme.spacing(1)) { buttons }.labelStyle(.iconOnly).fixedSize()
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary)).layoutPriority(1)
        }
        if let job = store.order, !store.showOrder, job.state != nil, job.undeployed == nil {
            if store.activeOrder {
                PanelBanner(title: L("manage-issue-start"), progress: true,
                            buttons: [BannerButton(title: L("ui-issue-progress")) { store.setOrderVisible(job, true) }])
            } else if job.finished {
                PanelBanner(title: job.names.first ?? L("manage-issue-start"),
                            buttons: [BannerButton(title: L("ui-issue-progress")) { store.setOrderVisible(job, true) }])
            }
        }
        pendingDeployments
        ForEach(view?.unsaved ?? [], id: \.self) { id in DNSSettingsWarning(id: id) }
        if pane.missing { PanelBanner(title: L("manage-not-found"), symbol: .warning, alert: true) }
        if let message = store.certResult {
            PanelBanner(title: message, symbol: .check, dismiss: { store.certResult = nil })
        }
        if let reason = store.renewalIssue {
            PanelBanner(title: reason, alert: true, buttons: [BannerButton(title: L("ui-cert-reattach")) { Task { await store.refresh() } }])
        }
        if let view {
            PanelHeader {
                Text(metadata(view)).truncationMode(.middle)
                Spacer(minLength: 0)
                if settings.snapshot.certNotice { Text(L("ui-cert-daily")).padding(.trailing, theme.spacing(2)) }
            }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            if case .failed(let file, let line, let problem) = view.nginx {
                PanelBanner(title: L("ui-cert-nginx-error"), detail: L("ui-cert-line", [
                    "file": file, "line": String(line), "reason": problem.title
                ]), alert: true)
            }
            if view.certs.isEmpty && view.unreadable.isEmpty && view.pending.isEmpty {
                ContentUnavailableView {
                    theme.emptyStateLabel(L("ui-cert-empty"), icon: .sealCheck)
                } description: {
                    Text(L("ui-cert-empty-detail"))
                }
            } else {
                table(view)
            }
        }
    }

    @ViewBuilder private var buttons: some View {
        Button(action: store.requestCertificate) { Label(L("manage-issue-start"), icon: .plus) }
            .rokanTooltip(L("ui-tip-cert-issue")).accessibilityIdentifier("cert-issue")
        Button { store.upload = CertificateDraft() } label: { Label(L("manage-cert-upload"), icon: .export) }
            .rokanTooltip(L("ui-tip-cert-upload")).disabled(store.refused(.certificate(id: nil)))
    }

    @ViewBuilder private var pendingDeployments: some View {
        ForEach(store.undeployed.keys.sorted(), id: \.self) { id in
            if let job = store.undeployed[id], store.selectedCert?.rokanID != id {
                PanelBanner(title: job.names.first ?? L("manage-issue-deployment"), detail: store.deploymentFailure(job),
                            symbol: .warning, alert: true, buttons: [BannerButton(title: L(job.retryKey)) { store.retryDeployment(job) }])
                    .disabled(store.refused(.issue(staging: false)))
            }
        }
    }

    private func metadata(_ view: CertView) -> String {
        var parts = [store.snapshot.name]
        if let version = view.certbot { parts.append(version.isEmpty ? "certbot" : "certbot " + version) }
        if view.nginx == .read { parts.append(L("ui-cert-nginx")) }
        return parts.joined(separator: " · ")
    }

    @ViewBuilder private func table(_ view: CertView) -> some View {
        let rows = store.certPane.rows.map { view.certs[Int($0)] }
        let trouble = store.certPane.unreadable.map { view.unreadable[Int($0)] }
        columns(nil)
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(rows.map { (id: certRowId(cert: $0), item: $0) }, id: \.id) { id, item in
                        Button { store.select(item) } label: { columns(item) }
                            .buttonStyle(.plain).accessibilityAddTraits(store.selectedCert == item ? .isSelected : [])
                            .id(id)
                    }
                    ForEach(trouble, id: \.path) { item in
                        PanelTableRow {
                            HStack(spacing: theme.spacing(1)) {
                                StatusDot(state: .offline).accessibilityHidden(true)
                                Text(verbatim: item.path).font(Font(theme.font(.mono))).truncationMode(.middle).rokanTooltip(item.path, when: .truncated)
                            }.frame(maxWidth: .infinity, alignment: .leading)
                            Color.clear.frame(width: CGFloat(theme.metrics.h56 * 3))
                            let reason = L("ui-cert-trouble", ["reason": item.problem.title])
                            Text(reason).rokanTooltip(reason, when: .truncated)
                                .frame(maxWidth: CGFloat(theme.metrics.h44 * 2 + theme.metrics.h32 * 8) + theme.spacing(1), alignment: .leading)
                        }
                    }
                    if rows.isEmpty && trouble.isEmpty {
                        EmptyResults(page: "manage-certs", filtered: store.certPane.attention || !store.certPane.query.isEmpty) {
                            store.filterCerts(attention: false, query: "")
                        }
                    }
                }
            }
            .onMoveCommand { direction in
                if let current = store.selectedCert, let item = rows.neighbour(of: current, moving: direction, vertical: true) {
                    store.select(item)
                    proxy.scrollTo(certRowId(cert: item))
                }
            }
            .onChange(of: store.certPane.reveal, initial: true) {
                if let item = store.selectedCert { proxy.scrollTo(certRowId(cert: item)) }
            }
        }
    }

    private func columns(_ item: CertItem?) -> some View {
        PanelTableRow(header: item == nil, selected: item != nil && item == store.selectedCert) {
            HStack(spacing: theme.spacing(1)) {
                if let item { StatusDot(state: DotState(certDot(cert: item))).accessibilityHidden(true) }
                let name = item.map(certPrimaryName)
                Text(name ?? L("ui-cert-domains")).truncationMode(.middle).rokanTooltip(name ?? "", when: .truncated)
                if let item, item.names.count > 1 {
                    Text(verbatim: "+\(item.names.count - 1)").foregroundStyle(theme.color(.textTertiary))
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
            Text(item.map { certExpiry(status: $0.status, days: $0.days, detail: false) } ?? L("ui-cert-expiry")).foregroundStyle(theme.color(item?.color ?? .textTertiary))
                .frame(width: CGFloat(theme.metrics.h56 * 3), alignment: .leading)
            Text(item?.source ?? L("ui-manage-source"))
                .frame(width: CGFloat(theme.metrics.h44 * 2), alignment: .leading)
            Text(item?.issuer ?? L("ui-cert-issuer")).rokanTooltip(item?.issuer ?? L("ui-tip-cert-issuer"), when: item == nil ? .always : .truncated)
                .frame(maxWidth: CGFloat(theme.metrics.h32 * 8), alignment: .leading)
                .foregroundStyle(theme.color(.textTertiary))
        }
    }
}

private extension NginxProblem {
    @MainActor var title: String {
        switch self {
        case .syntax: L("manage-cert-syntax")
        case .tooManyFiles: L("manage-cert-many")
        case .tooLarge: L("manage-cert-large")
        case .tooDeep: L("manage-cert-deep")
        case .unreadable: L("manage-cert-unreadable")
        }
    }
}

private extension CertProblem {
    @MainActor var title: String {
        switch self {
        case .notRegular: L("ui-cert-regular")
        case .tooLarge: L("manage-cert-large")
        case .notCertificate: L("ui-cert-invalid")
        case .unreadable: L("manage-cert-unreadable")
        }
    }
}

struct CertInspector: View {
    let cert: CertItem
    @State private var uploadedAt: UInt64?
    @State private var readingTime = true
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(AiStore.self) private var ai
    private var theme: Theme { settings.theme }
    private var renewal: RenewalState? { store.renewal?.name == cert.certbot?.name ? store.renewal : nil }

    var body: some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            if cert.rokanID != nil {
                ViewThatFits(in: .horizontal) {
                    rokanActions.fixedSize()
                    rokanActions.labelStyle(.iconOnly).fixedSize()
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                if let id = cert.rokanID, let job = store.undeployed[id] {
                    PanelBanner(title: store.deploymentFailure(job, renewal: cert.canBind), detail: cert.canBind ? L("ui-issue-renew-old") : nil,
                                symbol: .warning, alert: true,
                                buttons: [BannerButton(title: L(job.retryKey)) { store.retryDeployment(job) }]).disabled(store.refused(.issue(staging: false)))
                } else if let failure = cert.issued.flatMap(renewalFailure) {
                    PanelBanner(title: failure.title, detail: failure.detail, symbol: .warning, alert: true)
                } else if cert.issued?.validation == .dns && !cloud && !unsaved {
                    PanelBanner(title: L("ui-issue-manual-renew"))
                }
            } else if let bot = cert.certbot {
                if renewal?.running == true && store.renewalIssue == nil {
                    HStack(spacing: theme.spacing(1)) {
                        Spinner()
                        Text(L("ui-cert-renewing"))
                    }
                    note(L("ui-cert-running"))
                } else {
                    HStack(spacing: theme.spacing(1)) {
                        Button { renew(.normal) } label: {
                            Label(L("manage-cert-renew"), icon: .arrowClockwise)
                        }
                        Button(L("manage-cert-test")) { renew(.test) }.disabled(!bot.testAvailable).rokanTooltip(L("ui-tip-cert-test"))
                    }.buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(!store.canRenew)
                }
                if store.certs?.certbot == nil { note(L("ui-cert-missing")) }
                if let text = certRenewalNote(cert: cert), renewal?.outcome != .timedOut { note(text, color: .statusWarn) }
                if !bot.testAvailable { Text(L("ui-cert-no-test", ["issuer": cert.issuer])) }
                if let renewal {
                    result(renewal)
                    if let message = renewal.refreshIssue { Text(verbatim: message).foregroundStyle(theme.color(.statusWarn)) }
                    if store.renewalOutput.truncated { note(L("ui-cert-truncated")) }
                    if !store.renewalOutput.text.isEmpty { PanelOutput(text: store.renewalOutput.text) }
                }
            } else { note(L("ui-cert-unmanaged")) }
        }
        .frame(maxWidth: .infinity, alignment: .leading).padding(theme.spacing(2))
        DetailSections(page: "manage-certs", order: DetailOrder(ids: ["domains", "certificate", "sites", "files"]),
                       hidden: cert.usedBy.isEmpty && cert.sites.isEmpty && !cert.usageIncomplete ? ["sites"] : []) { id, expanded in
            section(id, expanded)
        }
        .task(id: cert.dns) { if cloud { await ai.reload() } }
    }

    private var unsaved: Bool { store.certs?.unsaved.contains(cert.rokanID ?? "") == true }
    private var cloud: Bool {
        if case .cloudflare = cert.dns { return true }
        return false
    }

    private func validation(_ meta: IssuedMeta) -> String {
        if meta.validation == .http { return L("ui-issue-http") }
        guard case .cloudflare(let id, _) = cert.dns else { return L("ui-issue-manual-dns") }
        guard let secret = ai.secrets.first(where: { $0.id == id }) else { return "DNS · Cloudflare" }
        return L("ui-issue-cloud", ["name": secret.name])
    }

    private var rokanActions: some View {
        let refused = store.refused(.certificate(id: cert.rokanID))
        return HStack(spacing: theme.spacing(1)) {
            if cert.issued != nil {
                Button {
                    store.requestRenewal(cert)
                } label: { Label(L("manage-cert-renew") + "…", icon: .arrowClockwise) }.disabled(store.refused(.issue(staging: false)) || store.undeployed[cert.rokanID ?? ""] != nil)
                    .rokanTooltip(L("ui-tip-cert-renew"))
            }
            Button {
                if cert.issued != nil { store.orderConfirmation = .replace(cert) }
                else { store.upload = CertificateDraft(replacing: cert) }
            } label: { Label(L("ui-shortcut-replace") + "…", icon: .export) }.disabled(refused).rokanTooltip(L("ui-tip-cert-replace"))
            Button { store.deletingCert = cert } label: { Label(L("ui-delete") + "…", icon: .trash) }.disabled(refused).rokanTooltip(L("ui-tip-cert-delete"))
        }
    }

    @ViewBuilder private func section(_ id: String, _ expanded: Binding<Bool>) -> some View {
        switch id {
        case "domains":
            PanelShell(title: L("ui-cert-domains"), meta: String(cert.names.count), embedded: true, expanded: expanded, expansionRows: cert.names.count) {} content: {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(cert.names.indices, id: \.self) { i in
                        Text(verbatim: cert.names[i]).font(Font(theme.font(.mono, weight: .bold))).textSelection(.enabled)
                            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h24), alignment: .leading)
                            .modifier(ExpansionRow(index: i))
                    }
                }.padding(.horizontal, theme.spacing(3))
            }
        case "certificate":
            PanelShell(title: L("ui-cert-file"), embedded: true, expanded: expanded) {} content: {
                VStack(spacing: 0) {
                    line("ui-manage-status", certExpiry(status: cert.status, days: cert.days, detail: true), color: cert.color)
                    line("ui-cert-issuer", cert.issuer)
                    line("ui-cert-valid", date(cert.notBefore) + " → " + date(cert.notAfter))
                    if let bot = cert.certbot {
                        switch bot.auto {
                        case .enabled(let by): line("ui-cert-auto", L("ui-manage-enabled") + " · " + by)
                        case .notFound: line("ui-cert-auto", L("ui-cert-no-job"), color: .statusWarn)
                        case .impossible: line("ui-cert-auto", L("ui-cert-impossible"), color: .statusWarn)
                        }
                    }
                    if let meta = cert.issued {
                        line("ui-manage-source", L("ui-issue-origin"))
                        line("ui-issue-validation", validation(meta))
                        line("ui-cert-auto", L(unsaved ? "ui-issue-unsaved" : meta.validation == .http && meta.autoRenew ? "ui-issue-auto" : cloud ? "ui-issue-cloud-auto" : "ui-issue-manual-auto"))
                        line("ui-issue-last", meta.lastAttempt.map { manageTime(stamp: $0.at) + " · " + L($0.ok ? "ui-issue-ok" : "ui-failed") } ?? "—")
                        if let next = meta.nextAttempt { line("ui-issue-next", manageTime(stamp: next)) }
                    }
                    if cert.origin == .uploaded { line("ui-manage-source", "Rokan · " + L("ui-transfers-upload")) }
                    if cert.public == false { line("ui-cert-trust", L("ui-cert-untrusted"), color: .statusWarn) }
                    line("ui-keys-tab", cert.key)
                    line("ui-cert-serial", cert.serial, mono: true)
                    line("ui-cert-fingerprint", cert.fingerprint, mono: true)
                }.padding(.horizontal, theme.spacing(3))
            }
        case "sites":
            if cert.usageIncomplete { Text(L("manage-cert-incomplete")).foregroundStyle(theme.color(.textAlert)) }
            let rows = store.certSites(cert)
            if !rows.isEmpty {
                PanelShell(title: L("ui-cert-sites"), meta: String(rows.count), embedded: true, expanded: expanded, expansionRows: rows.count) {} content: {
                    ForEach(rows.indices, id: \.self) { index in
                        let row = rows[index]
                        Group {
                            if let target = row.target {
                                Button { store.showSite(target) } label: { ListRow(text: row.name, meta: row.ports, mono: true) }
                                    .buttonStyle(.plain).accessibilityIdentifier("cert-site-\(index)")
                            } else { ListRow(text: row.name, meta: row.ports, mono: true).textSelection(.enabled) }
                        }.modifier(ExpansionRow(index: index))
                    }
                    if cert.usedBy.isEmpty {
                        note(L("ui-cert-sites-note")).frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, theme.spacing(3))
                    }
                }
            }
        default:
            PanelShell(title: L("ui-panel-files"), embedded: true, expanded: expanded, expansionRows: cert.paths.count) {} content: {
                VStack(spacing: 0) {
                    ForEach(cert.paths.indexed, id: \.element) { index, path in
                        line("ui-cert-file", path, mono: true).modifier(ExpansionRow(index: index))
                    }
                    if cert.origin == .uploaded, let id = cert.rokanID {
                        let time = readingTime ? "…" : uploadedAt.map { manageTime(stamp: $0) } ?? L("ui-cert-unreadable")
                        line("ui-cert-upload-time", time)
                            .accessibilityLabel(L("ui-cert-upload-time") + ", " + time)
                            .task(id: [store.snapshot.connection, id, cert.fingerprint]) {
                                readingTime = true
                                let time = await store.uploadedAt(id)
                                guard !Task.isCancelled else { return }
                                uploadedAt = time
                                readingTime = false
                            }
                    }
                    if let bot = cert.certbot {
                        line("ui-cert-auth", bot.authenticator == "nginx" ? L("ui-cert-plugin") : bot.authenticator)
                        if bot.hooks { line("ui-cert-hooks", L("ui-manage-enabled")) }
                    }
                }.padding(.horizontal, theme.spacing(3))
            }
        }
    }

    private func renew(_ mode: RenewMode) {
        guard store.selectedCert == cert else { return }
        store.renew(mode)
    }

    private func date(_ stamp: UInt64) -> String {
        let day = Date(timeIntervalSince1970: Double(stamp))
        return day.formatted(.iso8601.year().month().day())
    }

    private func note(_ text: String, color: ThemeColorName = .textTertiary) -> some View {
        Text(text).font(Font(theme.font(.small))).foregroundStyle(theme.color(color)).fixedSize(horizontal: false, vertical: true)
    }

    private func line(_ key: String, _ value: String, mono: Bool = false, color: ThemeColorName = .text) -> some View {
        KeyValueLine(title: L(key), value: value, mono: mono, color: color, identifier: key)
    }

    @ViewBuilder private func result(_ job: RenewalState) -> some View {
        if let text = job.result {
            let lines = text.split(separator: "\n", maxSplits: 1)
            let passed = job.outcome == .passed || job.outcome == .renewed
            let early = job.outcome == .notDue
            HStack(spacing: theme.spacing(1)) {
                Image(icon: passed ? .check : early ? .clock : .warning).glyph(CGFloat(theme.metrics.icon))
                    .foregroundStyle(theme.color(passed ? .statusOk : early ? .icon : .textAlert)).accessibilityHidden(true)
                Text(verbatim: String(lines.first ?? "")).foregroundStyle(theme.color(passed || early ? .text : .textAlert))
            }
            if lines.count == 2 {
                Text(verbatim: String(lines[1])).font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(job.reloadFailed ? .statusWarn : .textSecondary))
            }
            if job.outcome == .passed { note(L("ui-cert-passed-detail")) }
            if early {
                Text(L("ui-cert-not-due-detail", ["days": String(cert.days)]))
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                Button(L("ui-cert-force")) { store.forceCert = cert }.rokanTooltip(L("ui-tip-cert-force"))
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).disabled(!store.canRenew)
            }
        }
    }
}

struct ForceRenewal: View {
    let cert: CertItem
    @Environment(ManageStore.self) private var store

    var body: some View {
        let text = store.forceRenewalText(certPrimaryName(cert: cert), days: cert.days)
        ConfirmDialog(title: text.title, description: text.message,
                      action: text.action, danger: true, identifier: "cert-force", actionHelp: L("ui-tip-cert-force"),
                      cancel: { store.forceCert = nil }, confirm: {
                          guard store.forceCert == cert, store.selectedCert == cert else { return }
                          store.renew(.force)
                      })
    }
}
