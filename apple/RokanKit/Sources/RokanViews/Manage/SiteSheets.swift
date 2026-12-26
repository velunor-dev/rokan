// The form and the text editor retain their own draft until a successful write.
// A certificate upload opened from the form belongs to that sheet.
// Keep collapsed options above the footer. Expanded fields scroll with
// the rest of the form so a long rule or account list stays reachable.
// The fields above them take their content height until the form comes within spacing(4)
// of the window's top and bottom; only then do they scroll. Their room is that bound less
// the rest of the dialog, measured as the dialog's height less the scroll view's.
// While they overflow, an h28 fade over their bottom edge and matching bottom padding show there is more.
// The content height is measured before that padding so the padding never keeps itself on.
// With a failure shown they keep at least h32 × 4, and the diagnostic output is capped to what is left
// after that floor, so it gives way before the fields do. Their room then counts the output too.
// Keyboard focus scrolling has no hook for the fade, so a focused control can stop under it.
import RokanCore
import RokanKit
import SwiftUI

struct SiteSheets: ViewModifier {
    @Environment(ManageStore.self) private var store
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    func body(content: Content) -> some View {
        @Bindable var store = store
        @Bindable var stats = store.stats
        content
            .sheet(isPresented: $stats.editing) { StatsSettingsDialog() }
            .sheet(isPresented: Binding(get: { store.showOrder }, set: { visible in
                if !visible && store.showOrder { store.closeOrder() }
            })) {
                if let job = store.order { CertIssue(job: job) }
            }
            .sheet(item: $store.orderConfirmation) { confirmation in
                switch confirmation {
                case .renew(let cert):
                    ConfirmDialog(title: L("ui-issue-early", ["name": certPrimaryName(cert: cert)]),
                                  description: L(cert.issued?.autoRenew == true ? "ui-issue-early-note" : "ui-issue-manual-early",
                                                 ["days": String(cert.days)]),
                                  action: L("manage-cert-renew"), danger: false, identifier: "issue-renew",
                                  cancel: { store.orderConfirmation = nil },
                                  confirm: { store.requestRenewal(cert, confirmed: true) })
                case .replace(let cert):
                    ConfirmDialog(title: L("ui-issue-replace"),
                                  description: L("ui-issue-replace-note", ["name": certPrimaryName(cert: cert)]),
                                  action: L("ui-issue-replace-go"), danger: false, identifier: "issue-replace",
                                  cancel: { store.orderConfirmation = nil }, confirm: {
                                      store.orderConfirmation = nil
                                      if store.selectedCert == cert { store.upload = CertificateDraft(replacing: cert) }
                                  })
                }
            }
            .sheet(item: $store.siteDraft) { SiteForm(draft: $0, maxHeight: window.size.height - 2 * settings.theme.spacing(4)) }
            .sheet(item: $store.configEditor) { ConfigEditor(draft: $0) }
            .sheet(item: $store.sitePrompt) { SiteConfirmation(request: $0) }
            .sheet(item: Binding(get: { store.section == .certs ? store.upload : nil }, set: { store.upload = $0 })) {
                CertUpload(draft: $0)
            }
            .sheet(isPresented: Binding(get: { store.deletingCert != nil }, set: { if !$0 { store.deletingCert = nil } })) {
                if let cert = store.deletingCert { DeleteCertificate(cert: cert) }
            }
    }
}

struct SiteText: View {
    let label: String
    @Binding var text: String
    let height: CGFloat
    var placeholder = ""
    var invalid = false
    var compact = false
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        TextEditor(text: $text)
            .font(compact ? Font(theme.font(.small)).monospaced() : Font(theme.font(.mono))).scrollContentBackground(.hidden)
            .autocorrectionDisabled()
            .frame(height: height)
            .overlay(alignment: .topLeading) {
                if text.isEmpty {
                    Text(placeholder).foregroundStyle(theme.color(.textTertiary)).padding(.leading, theme.spacing(1))
                        .allowsHitTesting(false).accessibilityHidden(true)
                }
            }
            .padding(theme.spacing(1))
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            .overlay {
                if invalid {
                    RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                        .strokeBorder(theme.color(.statusWarn), lineWidth: CGFloat(theme.metrics.accentLine)).allowsHitTesting(false)
                }
            }
            .accessibilityLabel(label)
    }
}

struct SiteOutput: View {
    let text: String
    var close: (@MainActor () -> Void)?
    @Environment(\.pasteboard) private var pasteboard
    var body: some View {
        VStack(alignment: .leading) {
            PanelOutput(text: text)
            HStack {
                Button { pasteboard.copy(text) } label: { Label(L("ui-site-copy"), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                Spacer()
                if let close { IconButton(symbol: .x, label: L("ui-close"), size: .inline, action: close) }
            }
        }
    }
}

struct SiteForm: View {
    @Bindable var draft: SiteDraft
    let maxHeight: CGFloat
    @Environment(ManageStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var pasteboard
    @State private var rules = false
    @State private var origin = false
    @State private var access = false
    @State private var custom = false
    @State private var uncovered: [String] = []
    @State private var contentHeight: CGFloat = 0
    @State private var scrollHeight: CGFloat = 0
    @State private var dialogHeight: CGFloat = 0
    @State private var outputHeight: CGFloat = 0
    private var theme: Theme { settings.theme }
    private var cert: CertItem? { store.certs?.certs.first { $0.binding != nil && $0.binding == draft.binding } }

    var body: some View {
        @Bindable var store = store
        let problem = store.check(draft)
        let title = draft.original == nil ? L("manage-site-create") : L("manage-site-save") + " · " + draft.name
        FormDialog(title: title, close: close, width: .small) {
            let expanded = (draft.kind != .redirect && rules) || origin || access || custom
            let options = VStack(alignment: .leading, spacing: theme.spacing(1)) { advanced(problem) }
            let diagnostic = draft.output == nil ? 0 : outputHeight
            let room = maxHeight - dialogHeight + scrollHeight + diagnostic
            let reserve = draft.message == nil && draft.output == nil ? 0 : min(contentHeight, CGFloat(theme.metrics.h32 * 4))
            let height = max(min(contentHeight, room - diagnostic), reserve)
            let fade = contentHeight > height ? CGFloat(theme.metrics.h28) : 0
            VStack(spacing: 0) {
                ScrollViewReader { reader in
                    ScrollView {
                        VStack(alignment: .leading, spacing: theme.spacing(2)) {
                            basics(problem)
                            tls(problem)
                            switch draft.kind {
                            case .proxy: proxy(problem)
                            case .static: directory(problem)
                            case .redirect: redirect(problem)
                            }
                            if expanded { options.id("site-options") }
                        }.padding(.horizontal, theme.spacing(0))
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                            .padding(.bottom, fade)
                    }
                    .frame(height: max(height, 0))
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { scrollHeight = $0 }
                    .accessibilityIdentifier("site-form-fields")
                    .overlay(alignment: .bottom) {
                        if fade > 0 {
                            let paper = theme.color(.panelRaised)
                            LinearGradient(colors: [paper.opacity(0), paper], startPoint: .top, endPoint: .bottom)
                                .frame(height: fade).allowsHitTesting(false).accessibilityHidden(true)
                        }
                    }
                    #if canImport(RokanMock)
                    .onAppear {
                        if draft.previewSecurity { origin = true; access = true }
                    }
                    #endif
                    .onChange(of: expanded) { _, open in
                        if open { reader.scrollTo("site-options", anchor: .top) }
                    }
                }
                if !expanded { options.padding(.horizontal, theme.spacing(0)) }
            }
            if let message = draft.message {
                PanelBanner(title: draft.failureTitle ?? message, detail: draft.failureTitle == nil ? nil : message,
                            symbol: .warning, alert: true)
            }
            if draft.conflict {
                Button(L("ui-site-reread")) { Task { await store.rereadSite(draft) } }
            }
            if let output = draft.output {
                PanelOutput(text: output, maxHeight: max(room - reserve, 0))
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { outputHeight = $0 }
            }
        } actions: {
            if let output = draft.output {
                Button { pasteboard.copy(output) } label: { Label(L("ui-site-copy"), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
            } else if draft.message == nil { hint(L("ui-site-save-note")) }
            Spacer(minLength: 0)
            Button(L("ui-cancel"), action: close).buttonStyle(RokanButtonStyle(kind: .secondary)).fixedSize()
            Button(L(draft.requestsCertificate ? "ui-issue-site-save" : "ui-site-save")) {
                if draft.https, let cert { uncovered = draft.uncovered(by: cert) }
                if uncovered.isEmpty { save() }
            }.keyboardShortcut(.defaultAction).buttonStyle(RokanButtonStyle(kind: .primary))
                .fixedSize().disabled(!problem.isEmpty || !store.canEditSites).accessibilityIdentifier("site-save")
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { dialogHeight = $0 }
        .dropdownHost().disabled(store.savingSite).interactiveDismissDisabled(store.savingSite)
        .sheet(item: $store.upload) { CertUpload(draft: $0) }
        .sheet(isPresented: Binding(get: { !uncovered.isEmpty }, set: { if !$0 { uncovered = [] } })) {
            ConfirmDialog(title: L("ui-site-uncovered"), description: L("manage-cert-uncovered", ["domains": uncovered.joined(separator: L("list-separator"))]),
                          action: L("ui-site-bind"), danger: true, identifier: "site-bind",
                          cancel: { uncovered = [] }, confirm: { uncovered = []; save() })
        }
    }

    private func save() { store.saveSite(draft) }
    private func close() { store.siteDraft = nil }

    private func hint(_ value: String, _ color: ThemeColorName = .textTertiary) -> some View {
        Text(verbatim: value).font(Font(theme.font(.small))).foregroundStyle(theme.color(color)).fixedSize(horizontal: false, vertical: true)
    }

    private func failure(_ message: String) -> some View {
        ErrorText(text: message, role: .small).fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func error(_ issue: [SiteField: String], _ field: SiteField) -> some View {
        if let message = issue[field] { failure(message) }
    }

    @ViewBuilder private func basics(_ issue: [SiteField: String]) -> some View {
        HStack(alignment: .top) {
            VStack(alignment: .leading) {
                hint(L("ui-site-type"))
                SegControl(labelID: "ui-site-type", choices: [
                    Choice(value: SiteType.proxy, title: L("manage-site-proxy"), identifier: "site-proxy", help: L("ui-tip-site-proxy")),
                    Choice(value: .static, title: L("manage-site-static"), identifier: "site-static", help: L("ui-tip-site-static")),
                    Choice(value: .redirect, title: L("manage-site-redirect-type"), identifier: "site-redirect", help: L("ui-tip-site-redirect"))
                ], selected: draft.kind) { draft.kind = $0 }
                hint(L("ui-site-locked"))
            }.frame(width: CGFloat(theme.metrics.h32) * 7.25, alignment: .leading)
            VStack(alignment: .leading) {
                TextInput("ui-manage-name", text: $draft.name, identifier: "site-name", mono: true,
                          error: issue[.name], focusOnAppear: draft.original == nil)
                hint(L("ui-site-name-hint", ["name": draft.name]))
            }
        }.disabled(draft.original != nil)
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            hint(L("ui-cert-domains"))
            SiteText(label: L("ui-cert-domains"), text: $draft.domains, height: CGFloat(theme.metrics.h28 * 2), invalid: issue[.domains] != nil)
            error(issue, .domains)
            hint(L("ui-site-domains-hint"))
        }
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            TextInput("ui-site-http", text: $draft.http, identifier: "site-http", mono: true,
                      error: issue[.http]).frame(width: CGFloat(theme.metrics.h32) * 7.25)
            hint(L(draft.requestsCertificate ? "ui-issue-port" : "ui-site-http-hint"))
        }
    }

    @ViewBuilder private func tls(_ issue: [SiteField: String]) -> some View {
        Divider()
        HStack {
            Text("HTTPS").font(Font(theme.font(.title)))
            Spacer()
            Toggle(L("ui-site-https"), isOn: $draft.https).toggleStyle(RokanToggle())
        }
        if draft.https {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    hint(L("ui-cert-file"))
                    certificatePicker
                        .overlay {
                            if issue[.cert] != nil {
                                RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                                    .strokeBorder(theme.color(.statusWarn), lineWidth: CGFloat(theme.metrics.accentLine)).allowsHitTesting(false)
                            }
                        }
                    if draft.requestsCertificate { hint(L("ui-issue-site-note")) }
                    error(issue, .cert)
                }
                TextInput("ui-editor-port", text: $draft.port, identifier: "site-https-port", mono: true, error: issue[.https])
                    .frame(width: CGFloat(theme.metrics.h56 * 2)).accessibilityLabel(L("ui-site-https-port"))
            }
            HStack(spacing: theme.spacing(4)) {
                Checkbox(isOn: $draft.redirectTLS, label: L("ui-site-redirect-https"), identifier: "site-https-redirect")
                Checkbox(isOn: $draft.http2, label: "HTTP/2", identifier: "site-http2")
                Checkbox(isOn: $draft.hsts, label: "HSTS", identifier: "site-hsts")
            }
            if draft.hsts { hint(L("ui-site-hsts"), .statusWarn) }
        }
    }

    private var certificatePicker: some View {
        let items = store.certs?.certs.filter(\.canBind) ?? []
        var choices = items.map { item in
            let id = certRowId(cert: item)
            let name = certPrimaryName(cert: item)
            let expiry = certExpiry(status: item.status, days: item.days, detail: false)
            return Choice(value: id, title: name, identifier: "site-cert-" + id,
                          detail: expiry, spoken: name + " · " + item.issuer + " · " + expiry)
        }
        if draft.original == nil {
            choices.append(Choice(value: "issue", title: L("manage-issue-start") + "…", identifier: "site-cert-issue", actionIcon: .plus))
        }
        choices.append(Choice(value: "upload", title: L("manage-cert-upload") + "…", identifier: "site-cert-upload", actionIcon: .export))
        return Dropdown(titleID: "ui-site-select-cert", identifier: "site-cert-picker", choices: choices,
                        selected: draft.requestsCertificate ? "issue" : cert.map(certRowId) ?? L("ui-site-select-cert"), fills: true,
                        displayTitle: cert.map { $0.issuer + " · " + certSiteExpiry(cert: $0) }) { id in
            if id == "issue" { draft.binding = nil; draft.issueCertificate = true }
            else if id == "upload" { store.upload = CertificateDraft() }
            else if let item = items.first(where: { certRowId(cert: $0) == id }) { draft.binding = item.binding }
        }
    }

    private func heading(_ key: String, add: (() -> Void)? = nil) -> some View {
        HStack {
            Text(L(key)).font(Font(theme.font(.title)))
            Spacer()
            if let add {
                Button(action: add) { Label(L("ui-fw-add"), icon: .plus) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).accessibilityLabel(L("ui-fw-add") + " " + L(key))
            }
        }
    }

    @ViewBuilder private func proxy(_ issue: [SiteField: String]) -> some View {
        Divider()
        heading("manage-site-proxy") { draft.proxies.append(SiteProxy(path: "", target: "", websocket: false)) }
        HStack {
            hint(L("ui-files-path")).frame(width: CGFloat(theme.metrics.h56 * 2), alignment: .leading)
            hint(L("ui-site-target"))
        }
        ForEach(draft.proxies.indices, id: \.self) { i in
            HStack(alignment: .top, spacing: theme.spacing(1)) {
                TextInput("ui-files-path", text: $draft.proxies[i].path, identifier: "proxy-path-\(i)", mono: true, error: issue[.proxyPath(row: UInt32(i))], showsLabel: false)
                    .frame(width: CGFloat(theme.metrics.h56 * 2))
                TextInput("ui-site-target", text: $draft.proxies[i].target, identifier: "proxy-target-\(i)", mono: true, error: issue[.proxyTarget(row: UInt32(i))], showsLabel: false)
                Checkbox(isOn: $draft.proxies[i].websocket, label: "WebSocket", identifier: "proxy-ws-\(i)")
                    .fixedSize().frame(height: CGFloat(theme.metrics.h32))
                IconButton(symbol: .trash, label: L("ui-site-remove-proxy", ["row": String(i + 1)]), size: .inline) { draft.proxies.remove(at: i) }
                    .frame(height: CGFloat(theme.metrics.h32))
            }
        }
        error(issue, .proxies)
        if !draft.proxyExample.isEmpty { hint(draft.proxyExample) }
    }

    @ViewBuilder private func directory(_ issue: [SiteField: String]) -> some View {
        Divider()
        heading("ui-site-root")
        TextInput("ui-container-folder", text: $draft.root, identifier: "site-root", mono: true, error: issue[.root])
        hint(L("ui-site-root-hint", ["user": hosts.hosts.row(id: store.snapshot.connection)?.user ?? ""]))
        TextInput("ui-site-index", text: $draft.index, identifier: "site-index", mono: true, error: issue[.index])
        hint(L("ui-site-index-hint"))
    }

    @ViewBuilder private func redirect(_ issue: [SiteField: String]) -> some View {
        Divider()
        heading("manage-site-redirect-type")
        TextInput("ui-site-target", text: $draft.redirect.target, identifier: "site-target", mono: true, error: issue[.redirect])
        hint(L("ui-site-method"))
        SegControl(labelID: "ui-site-method", choices: [
            Choice(value: true, title: L("ui-site-permanent"), identifier: "site-301", help: L("ui-tip-redirect-301")),
            Choice(value: false, title: L("ui-site-temporary"), identifier: "site-302", help: L("ui-tip-redirect-302"))
        ], selected: draft.redirect.permanent) { draft.redirect.permanent = $0 }
        Checkbox(isOn: $draft.redirect.keepPath, label: L("ui-site-keep"), identifier: "redirect-path").rokanTooltip(L("ui-tip-redirect-keep"))
        if let domain = draft.domains.split(whereSeparator: \.isNewline).first?.trimmingCharacters(in: .whitespaces), !draft.redirect.target.isEmpty {
            hint(L("ui-site-redirect-example", ["source": domain + "/a?b=1", "target": draft.redirect.target + (draft.redirect.keepPath ? "/a?b=1" : "")]))
        }
    }

    @ViewBuilder private func advanced(_ issue: [SiteField: String]) -> some View {
        if draft.kind != .redirect {
            Divider()
            DisclosureGroup(isExpanded: $rules) {
                heading("ui-site-rules") { draft.rules.append(SiteRule(path: "", target: "", permanent: true)) }
                ForEach(draft.rules.indices, id: \.self) { i in
                    HStack {
                        TextInput("ui-files-path", text: $draft.rules[i].path, identifier: "rule-path-\(i)", mono: true, error: issue[.rulePath(row: UInt32(i))], showsLabel: false)
                            .frame(width: CGFloat(theme.metrics.h56 * 2))
                        TextInput("ui-site-target", text: $draft.rules[i].target, identifier: "rule-target-\(i)", mono: true, error: issue[.ruleTarget(row: UInt32(i))], showsLabel: false)
                        SegControl(labelID: "ui-site-method", choices: [
                            Choice(value: true, title: "301", identifier: "rule-301-\(i)", help: L("ui-tip-redirect-301")),
                            Choice(value: false, title: "302", identifier: "rule-302-\(i)", help: L("ui-tip-redirect-302"))
                        ], selected: draft.rules[i].permanent, size: .compact) { draft.rules[i].permanent = $0 }
                        IconButton(symbol: .trash, label: L("ui-site-remove-rule", ["row": String(i + 1)]), size: .inline) { draft.rules.remove(at: i) }
                    }
                }
            } label: { fold("ui-site-rules", draft.rules.isEmpty ? L("ui-shortcut-none") : String(draft.rules.count)) }
            error(issue, .rules)
            if !rules, let message = draft.rules.indices.lazy.compactMap({ i in
                issue[.rulePath(row: UInt32(i))] ?? issue[.ruleTarget(row: UInt32(i))]
            }).first {
                failure(message)
            }
        }
        Divider()
        DisclosureGroup(isExpanded: $origin) {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                HStack {
                    Text(L("ui-sec-proxy"))
                    Spacer()
                    Toggle(L("ui-sec-proxy"), isOn: $draft.proxied).toggleStyle(RokanToggle())
                        .disabled(store.originUnavailable != nil && !draft.proxied)
                }.rokanTooltip(L("ui-tip-real-ip"))
                hint(store.originUnavailable ?? L("ui-sec-real"))
                if draft.proxied {
                    Text(L("ui-sec-provider"))
                    SegControl(labelID: "ui-sec-provider", choices: [
                        Choice(value: false, title: "Cloudflare", identifier: "site-cloudflare"),
                        Choice(value: true, title: L("ui-sec-custom"), identifier: "site-custom-proxy")
                    ], selected: draft.customProxy) { draft.customProxy = $0 }
                    if draft.customProxy {
                        Text(L("ui-sec-ranges"))
                        SiteText(label: L("ui-sec-ranges"), text: $draft.ranges, height: CGFloat(theme.metrics.h32 * 2), invalid: issue[.origin] != nil)
                    }
                    hint(L(draft.customProxy ? "ui-sec-ranges-note" : "ui-sec-cloud"))
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
        } label: {
            fold("ui-sec-origin", L(draft.proxied ? "ui-site-on" : "ui-site-off"))
        }
        error(issue, .origin)
        DisclosureGroup(isExpanded: $access) { accessFields(issue) } label: {
            fold("ui-site-access", L(draft.users.isEmpty && !draft.limited ? "ui-site-off" : "ui-site-on"))
        }
        error(issue, .users)
        if !access {
            let account = draft.users.indices.lazy.compactMap { i in
                issue[.user(row: UInt32(i))] ?? issue[.password(row: UInt32(i))]
            }.first
            if let message = account ?? issue[.rate] ?? issue[.burst] ?? issue[.ban] {
                failure(message)
            }
        }
        if !draft.users.isEmpty && (!draft.https || draft.binding == nil) {
            hint(L(draft.requestsCertificate ? "ui-issue-plain" : "ui-site-plain"), .statusWarn)
                .accessibilityIdentifier("site-password-warning")
        }
        Divider()
        HStack {
            Toggle(L("ui-site-stats-toggle"), isOn: $draft.stats)
                .toggleStyle(RokanToggle()).accessibilityIdentifier("site-stats-toggle")
            Text(L("ui-site-stats-toggle"))
        }
        hint(L("ui-site-stats-toggle-note"))
        Divider()
        DisclosureGroup(isExpanded: $custom) {
            SiteText(label: L("ui-site-custom"), text: $draft.custom, height: CGFloat(theme.metrics.h32 * 3), invalid: issue[.custom] != nil)
            hint(L("ui-site-custom-note"))
        } label: { fold("ui-site-custom", L(draft.custom.isEmpty ? "ui-shortcut-none" : "ui-site-on")) }
        error(issue, .custom)
    }

    private func fold(_ key: String, _ status: String) -> some View {
        HStack { Text(L(key)); Spacer(); hint(status) }
    }

    @ViewBuilder private func accessFields(_ issue: [SiteField: String]) -> some View {
        HStack {
            Text(L("ui-site-password"))
            Spacer()
            Toggle(L("ui-site-password"), isOn: Binding(get: { !draft.users.isEmpty }, set: {
                draft.users = $0 ? [SiteUser(name: "", password: nil)] : []
            })).toggleStyle(RokanToggle()).disabled(store.sites?.workerGroup != true && draft.users.isEmpty)
        }
        if store.sites?.workerGroup != true { hint(L("manage-site-no-worker"), .statusWarn) }
        if !draft.users.isEmpty {
            ForEach(draft.users.indices, id: \.self) { i in
                HStack(alignment: .bottom) {
                    TextInput("ui-editor-user", text: $draft.users[i].name, identifier: "site-user-\(i)", error: issue[.user(row: UInt32(i))], showsLabel: i == 0)
                        .frame(width: CGFloat(theme.metrics.h32 * 5))
                    let password = Binding(get: { draft.users[i].password ?? "" }, set: { draft.users[i].password = $0.isEmpty ? nil : $0 })
                    TextInput("ui-auth-password", text: password, identifier: "site-password-\(i)", secure: true, error: issue[.password(row: UInt32(i))],
                              placeholder: draft.original?.settings.users.contains(where: { $0.name == draft.users[i].name }) == true ? L("ui-site-unchanged") : "",
                              showsLabel: i == 0)
                    IconButton(symbol: .trash, label: L("ui-site-remove-user", ["row": String(i + 1)]), size: .inline) { draft.users.remove(at: i) }
                }
            }
            Button { draft.users.append(SiteUser(name: "", password: nil)) } label: { Label(L("ui-site-add-user"), icon: .plus) }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
            hint(L("ui-site-password-note"))
        }
        HStack {
            Text(L("ui-site-limit"))
            Spacer()
            Toggle(L("ui-site-limit"), isOn: $draft.limited).toggleStyle(RokanToggle())
        }
        if draft.limited {
            HStack(alignment: .top) {
                TextInput("ui-site-rate", text: $draft.rate, identifier: "site-rate", error: issue[.rate])
                VStack(alignment: .leading) {
                    TextInput("ui-site-burst", text: $draft.burst, identifier: "site-burst", error: issue[.burst])
                    hint(L("ui-site-burst-note"))
                }
            }
            HStack {
                Text(L("ui-sec-limit"))
                Spacer()
                Toggle(L("ui-sec-limit"), isOn: $draft.banning).toggleStyle(RokanToggle())
                    .disabled(store.banUnavailable != nil && !draft.banning)
            }
            if let reason = store.banUnavailable { hint(reason) }
            if draft.banning {
                BanFields(values: $draft.ban, error: issue[.ban])
                hint(L(draft.proxied ? "ui-sec-web-proxy" : "ui-sec-web"))
            }
        }
    }
}

private struct SiteConfirmation: View {
    let request: ManageStore.SitePrompt
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var deleteRoot = false
    @State private var deleting = false
    @State private var version: SiteVersion?

    private var detail: SiteDetail { request.detail }
    private var name: String { detail.settings.name }
    private func close() { store.sitePrompt = nil }
    private func change(_ action: SiteChange) {
        guard store.sitePrompt?.id == request.id else { return }
        store.changeSite(detail, action)
    }

    var body: some View {
        let args = ["name": name]
        switch deleting ? .delete : request.action {
        case .disable:
            ConfirmDialog(title: L("ui-site-disable-title", args), description: L("ui-site-disable-detail"),
                          action: L("manage-site-disable"), danger: true, identifier: "site-disable",
                          cancel: close, confirm: { change(.disable) })
        case .delete:
            ConfirmDialog(title: L("ui-site-delete-title", args), description: L("ui-site-delete-detail"),
                          action: L("manage-site-delete"), danger: true, identifier: "site-delete",
                          detail: detail.removableRoot.map { path in
                              AnyView(Checkbox(isOn: $deleteRoot, label: L("ui-site-delete-root", ["path": path]), identifier: "site-delete-root"))
                          }, cancel: close, confirm: { change(.delete(root: deleteRoot && detail.removableRoot != nil)) })
        case .edited:
            ConfirmDialog(title: L("ui-site-edited-title", args), description: L("ui-site-edited-detail", ["file": "rokan-\(name).conf"]),
                          action: L("manage-site-overwrite"), danger: false, identifier: "site-overwrite",
                          alternativeKind: .secondary, alternative: (L("manage-site-detach"), { change(.detach) }), cancel: close, confirm: { change(.overwrite) })
        case .missing:
            ConfirmDialog(title: L("ui-site-missing-title", args), description: L("ui-site-missing-detail"),
                          action: L("ui-site-regenerate"), danger: false, identifier: "site-regenerate",
                          alternativeKind: .secondary, alternative: (L("manage-site-delete") + "…", { deleting = true }), cancel: close, confirm: { change(.overwrite) })
        case .history:
            FormDialog(title: L("ui-site-history") + " · " + name, close: close) {
                VStack(spacing: 0) {
                    PanelTableRow(header: true) {
                        Text(L("ui-manage-time")).frame(width: CGFloat(settings.theme.metrics.h32 * 4), alignment: .leading)
                        Text(L("ui-shortcut-action"))
                        Spacer()
                    }
                    ForEach(detail.history, id: \.id) { item in
                        PanelTableRow {
                            if detail.history.first?.id == item.id {
                                versionLabel(item)
                                Mark(text: L("ui-site-current"))
                                Spacer()
                            } else {
                                RestoreRow(title: L("ui-site-restore-this"), restore: { version = item }) {
                                    versionLabel(item)
                                    Spacer()
                                }.disabled(!store.canEditSites)
                                    .accessibilityElement(children: .contain).accessibilityIdentifier("site-version-\(item.id)")
                            }
                        }
                    }
                }
            } actions: {
                Text(L("ui-site-history-note")).font(.caption)
                Spacer()
                Button(L("ui-close"), action: close).buttonStyle(RokanButtonStyle(kind: .secondary))
            }.dropdownHost().sheet(isPresented: Binding(get: { version != nil }, set: { if !$0 { version = nil } })) {
                if let version {
                    ConfirmDialog(title: L("ui-site-restore-title", ["time": manageTime(stamp: version.at)]), description: L("ui-site-restore-detail"),
                                  action: L("ui-site-restore"), danger: false, identifier: "site-restore",
                                  cancel: { self.version = nil }, confirm: { self.version = nil; change(.restore(version: version.id)) })
                }
            }
        }
    }

    @ViewBuilder private func versionLabel(_ item: SiteVersion) -> some View {
        Text(manageTime(stamp: item.at)).numeric().frame(width: CGFloat(settings.theme.metrics.h32 * 4), alignment: .leading)
        Text(action(item.action))
    }

    private func action(_ value: SiteAction) -> String {
        switch value {
        case .created: L("ui-site-version-create")
        case .saved: L("ui-site-version-edit")
        case .enabled: L("ui-site-version-enable")
        case .disabled: L("ui-site-version-disable")
        case .restored: L("ui-site-version-restore")
        case .overwritten: L("ui-site-version-overwrite")
        }
    }
}

private struct ConfigEditor: View {
    @Bindable var draft: ConfigDraft
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var backup: FileBackup?
    private func close() { store.configEditor = nil }

    var body: some View {
        let theme = settings.theme
        let file = draft.file
        FormDialog(title: L("ui-site-edit-config"), close: close, width: .configuration) {
            Label(file.path, icon: .fileText).font(Font(theme.font(.mono))).textSelection(.enabled)
            NumberedText(text: $draft.file.content, line: draft.line, label: L("ui-site-edit-config"), theme: theme)
                .frame(height: CGFloat(theme.metrics.h32) * (draft.output == nil ? 11 : 8))
                .clipShape(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            if let message = draft.message {
                PanelBanner(title: message, detail: draft.conflict ? nil : L("ui-site-preserved"),
                            symbol: .warning, alert: true)
            }
            if let output = draft.output { SiteOutput(text: output) }
            if draft.conflict {
                Button(L("ui-site-reread")) { Task { await store.openConfig(file.path) } }
            }
            if let impact = draft.impact {
                Text(impact)
                    .fixedSize(horizontal: false, vertical: true).font(Font(theme.font(.small)))
            }
        } actions: {
            RokanMenu(title: L("ui-site-history")) {
                for item in file.backups {
                    MenuEntry(title: manageTime(stamp: item.at, seconds: true), icon: .clockCounterClockwise) { backup = item }
                }
            } label: { Label(L("ui-site-history") + "…", icon: .clockCounterClockwise) }.fixedSize().disabled(file.backups.isEmpty || store.refused(.site))
            Text(L("ui-site-save-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button(L("ui-cancel"), action: close).buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-site-save")) { store.saveConfig(draft) }
                .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction).disabled(store.refused(.site) || !store.canEditFiles)
        }
        .dropdownHost().disabled(store.savingSite).interactiveDismissDisabled(store.savingSite)
        .sheet(isPresented: Binding(get: { backup != nil }, set: { if !$0 { backup = nil } })) {
            if let backup {
                ConfirmDialog(title: L("ui-site-restore-title", ["time": manageTime(stamp: backup.at)]), description: L("ui-site-file-restore"),
                              action: L("ui-site-restore"), danger: false, identifier: "site-file-restore", cancel: { self.backup = nil },
                              confirm: { self.backup = nil; store.saveConfig(draft, backup: backup.id) })
            }
        }
    }
}
