import RokanCore
import RokanKit
import SwiftUI

struct SitesPage: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var output: String?
    @State private var dismissed: SiteNotice?
    @State private var dismissedSource: String?
    @Environment(\.pasteboard) private var pasteboard
    private var theme: Theme { settings.theme }
    private let main = "/etc/nginx/nginx.conf"

    var body: some View {
        if store.stats.visible {
            SiteStatsPage()
        } else {
            list
        }
    }

    @ViewBuilder private var list: some View {
        let view = store.sites
        let rows = view?.sites ?? []
        let pane = store.sitePane
        let handwritten = Int(pane.handwritten)
        ManageToolbar {
            if view?.state == .ready {
                SegControl<Bool?>(labelID: "ui-panel-filter", choices: [
                    Choice(value: nil, title: L("ui-manage-all"), identifier: "sites-all", detail: String(rows.count)),
                    Choice(value: false, title: "Rokan", identifier: "sites-managed", detail: String(rows.count - handwritten)),
                    Choice(value: true, title: L("manage-site-manual"), identifier: "sites-manual", detail: String(handwritten), help: L("ui-site-manual-note"))
                ], selected: pane.manual, size: .compact) { store.filterSites(manual: $0, query: pane.query) }.fixedSize()
            }
        } actions: {
            if let view, view.state == .ready || !rows.isEmpty {
                ManageSearch(key: "ui-cert-search", text: Binding(get: { pane.query }, set: { store.filterSites(manual: pane.manual, query: $0) }))
                Button(action: store.newSite) {
                    Label(L("manage-site-create"), icon: .plus)
                }.buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(!store.canEditSites)
                if view.state == .ready, let service = pane.nginx {
                    Button { store.request(service, .start) } label: { Label(L("manage-start"), icon: .play) }
                        .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.refused(service, .start) || !store.canEditFiles)
                }
                RokanMenu {
                    MenuEntry(title: L("ui-site-main"), icon: .pencilSimple, enabled: store.canEditFiles) { openMain() }
                    MenuEntry(title: L("ui-site-service"), icon: .power) { store.showNginx() }
                } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more")) }
                    .fixedSize()
            }
        }
        if let view {
            if view.state == .ready {
                let check = store.packageCheck(.nginx)
                let labels = packageLabels(package: .nginx, installer: view.installer ?? .apt, action: .update,
                                           check: check, time: check?.shortTime, source: view.nginxSource ?? .system, checking: false)
                PanelHeader {
                    Text([store.snapshot.name, view.version.map { "nginx " + $0 }, view.nginxSource == nil ? nil : labels.source,
                          L(view.running ? "ui-manage-running" : "ui-site-stopped"),
                          view.directory.map { L("ui-site-directory", ["path": $0]) } ?? (view.include.needsInclude ? L("ui-include-needed") : nil)].compactMap { $0 }.joined(separator: " · "))
                        .truncationMode(.middle)
                    Spacer(minLength: 0)
                    PackageControls(package: .nginx, installer: view.installer)
                }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                if let note = labels.note, dismissedSource != store.snapshot.connection {
                    PanelBanner(title: note, detail: labels.checked,
                                dismiss: { dismissedSource = store.snapshot.connection })
                }
            }
            InstallView()
            if case .absent(let possible) = view.state {
                if store.installation == nil {
                    ContentUnavailableView {
                        theme.emptyStateLabel(L("ui-site-absent"), icon: .globe)
                    } description: {
                        Text(possible ? L(view.installer == .pacman ? "ui-site-package-arch" : "ui-site-package") : L("ui-site-no-package"))
                    } actions: {
                        if possible {
                            Button(L("manage-nginx-install")) { store.requestPackage(.nginx, action: .install) }
                                .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.refused(.package(package: .nginx)))
                        }
                    }
                }
            } else {
                if case .unmanaged(let reason) = view.state {
                    PanelBanner(title: reason, detail: L("ui-site-read-only"), symbol: .warning)
                }
                notices(view)
                table(pane.rows.map { rows[Int($0)] })
            }
        }
    }

    private func openMain() { Task { await store.openConfig(main) } }

    @ViewBuilder private func notices(_ view: SitesView) -> some View {
        if case .manual(let line, _) = view.include, let message = view.includeText {
            PanelBanner(title: message, symbol: .warning, buttons: [BannerButton(title: L("ui-menu-copy")) { pasteboard.copy(line) }])
            PanelOutput(text: line)
        }
        if let path = store.includeBackup {
            PackageSuccess(title: L("manage-include-done", ["path": path]), backup: path) { store.dismissInclude() }
        }
        if let detail = store.includeOutput {
            PanelBanner(title: L("ui-include-reverted"), detail: L("ui-site-not-reloaded"), alert: true,
                        buttons: [BannerButton(title: L("ui-site-output")) { output = detail }])
        }
        ForEach(view.notices, id: \.kind) { notice in
            switch notice.kind {
            case .noDirectory:
                PanelBanner(title: notice.text, detail: L("ui-site-include"), buttons: [BannerButton(title: L("ui-site-main-short"), action: openMain)])
                    .disabled(!store.canEditFiles)
            case .broken:
                if store.rejectedNginxUpdate == nil {
                    PanelBanner(title: notice.text, detail: L("ui-site-repair"), symbol: .warning, alert: true,
                                buttons: [BannerButton(title: L("ui-site-output")) { output = notice.detail }])
                }
            case .stopped:
                PanelBanner(title: notice.text, detail: L("ui-site-stopped-note"))
            case .restoreFailed:
                PanelBanner(title: notice.text, detail: [notice.detail, L("ui-site-check-files")].compactMap { $0 }.joined(separator: "\n"),
                            symbol: .warning, alert: true, buttons: [BannerButton(title: L("manage-site-restore"), action: store.restoreSites)])
                    .disabled(store.refused(.site) || view.state != .ready)
            case .restored:
                if dismissed != notice { PanelBanner(title: notice.text, detail: notice.detail, dismiss: { dismissed = notice }) }
            case .selinux:
                PanelBanner(title: notice.text, detail: L("ui-site-selinux-note"), symbol: .warning,
                            buttons: [BannerButton(title: L("ui-site-allow"), action: store.allowSELinux)])
                    .disabled(store.refused(.site) || !store.canEditFiles)
                    .accessibilityIdentifier("site-selinux")
            case .readIncomplete:
                if let path = notice.detail, store.canEditFiles {
                    PanelBanner(title: notice.text, detail: L("ui-site-read-note"), symbol: .warning,
                                buttons: [BannerButton(title: L("ui-site-edit-config") + "…") { Task { await store.openConfig(path) } }])
                        .accessibilityIdentifier("site-repair")
                } else {
                    PanelBanner(title: notice.text, detail: L("ui-site-read-note"), symbol: .warning)
                }
            }
        }
        if let title = view.unloaded {
            PanelBanner(title: title, symbol: .warning, alert: true, buttons: [BannerButton(title: L("ui-site-main-short"), action: openMain)])
                .disabled(!store.canEditFiles)
        }
        AddedAddress()
        if let result = store.siteResult {
            if result.banPending && store.siteDetail?.settings.name != store.savedName {
                PendingBan(result: result)
            }
            if !result.banPending {
                if let text = result.output {
                    PanelBanner(title: result.message, detail: L("ui-site-not-reloaded"), symbol: .warning, alert: true,
                                buttons: [BannerButton(title: L("ui-site-output")) { output = text }])
                } else {
                    PanelBanner(title: result.message, detail: result.applied && !store.savedName.isEmpty ? L("ui-site-applied", ["name": store.savedName]) : nil,
                                symbol: .check, dismiss: { store.dismissSavedSite() })
                }
            }
            if !result.closedPorts.isEmpty {
                PanelBanner(title: L("ui-site-closed", ["ports": result.closedPorts.map(String.init).joined(separator: L("list-separator")), "name": store.savedName]),
                            symbol: .warning, buttons: [BannerButton(title: L("ui-site-open")) { Task { await store.allowSitePorts() } }])
                    .disabled(store.refused(.firewall))
            }
        }
        if let output {
            SiteOutput(text: output) { self.output = nil }
        }
    }

    @ViewBuilder private func table(_ rows: [SiteItem]) -> some View {
        GeometryReader { geometry in
            let wide = geometry.size.width >= CGFloat(theme.metrics.h32) * 21
            VStack(spacing: 0) {
                columns(nil, wide)
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            ForEach(rows.map { (id: siteRowId(site: $0), row: $0) }, id: \.id) { id, row in
                                Button { Task { await store.selectSite(row) } } label: { columns(row, wide) }
                                    .buttonStyle(.plain).accessibilityAddTraits(store.selectedSite == row ? .isSelected : [])
                                    .accessibilityIdentifier("site-row-" + id)
                                    .rokanContextMenu(siteDomain(site: row)) {
                                        MenuEntry(title: L("ui-stats-view"), icon: .listBullets) {
                                            Task { await store.showStats(for: row, range: store.stats.range) }
                                        }
                                    }
                            }
                            if rows.isEmpty {
                                EmptyResults(page: "manage-sites", filtered: store.sitePane.manual != nil || !store.sitePane.query.isEmpty) {
                                    store.filterSites(manual: nil, query: "")
                                }
                            }
                        }
                    }
                    .onMoveCommand { direction in
                        if let row = store.selectedSite, let next = rows.neighbour(of: row, moving: direction, vertical: true) {
                            Task { await store.selectSite(next) }
                            proxy.scrollTo(siteRowId(site: next))
                        }
                    }
                    .onChange(of: store.sitePane.reveal, initial: true) {
                        if let row = store.selectedSite { proxy.scrollTo(siteRowId(site: row)) }
                    }
                }
            }
        }
    }

    private func columns(_ item: SiteItem?, _ wide: Bool) -> some View {
        PanelTableRow(header: item == nil, selected: item != nil && item == store.selectedSite) {
            HStack(spacing: theme.spacing(1)) {
                if let item { StatusDot(state: DotState(siteDot(site: item))).accessibilityLabel(item.conditionText) }
                let name = item.map(siteDomain)
                Text(name ?? L("ui-cert-domains")).truncationMode(.middle).rokanTooltip(name ?? "", when: .truncated)
                if let item, item.domains.count > 1 { Text("+\(item.domains.count - 1)") }
                if let item, item.condition != .enabled {
                    Text(item.conditionText).foregroundStyle(theme.color(item.condition == .disabled ? .textTertiary : .statusWarn))
                }
            }.frame(maxWidth: .infinity, alignment: .leading)
            Text(item?.typeText ?? L("ui-site-type")).frame(width: CGFloat(theme.metrics.h44 * 2), alignment: .leading)
            if wide {
                Text(item?.ports ?? L("ui-editor-port")).numeric().frame(width: CGFloat(theme.metrics.h20 * 4), alignment: .leading)
                Text(item.map { $0.target ?? "—" } ?? L("ui-site-target-column")).truncationMode(.middle).rokanTooltip(item?.target ?? "", when: .truncated)
                    .font(Font(theme.font(item == nil ? .small : .mono))).foregroundStyle(theme.color(.textSecondary))
                    .frame(width: CGFloat(theme.metrics.h24 * 9), alignment: .leading)
            }
            Text(item.map { row in
                if let days = row.days, let status = row.certStatus { return certExpiry(status: status, days: days, detail: false) }
                return "—"
            } ?? L("ui-cert-file"))
                .foregroundStyle(theme.color(item?.certStatus == .soon ? .statusWarn : [.expired, .urgent].contains(item?.certStatus) ? .textAlert : .textSecondary))
                .frame(width: CGFloat(theme.metrics.h32 * 4), alignment: .leading)
        }.foregroundStyle(theme.color(item?.condition == .disabled ? .textTertiary : .text))
    }
}

struct PackageDialog: View {
    let prompt: PackagePrompt
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let text = prompt.text
        let line = prompt.line
        let theme = settings.theme
        return FormDialog(title: text.title, close: { store.answerPackage(prompt, accept: false) }, width: .compact) {
            Text(text.message).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
                .fixedSize(horizontal: false, vertical: true)
            if let line { PanelOutput(text: line) }
        } actions: {
            Button(L("ui-cancel"), role: .cancel) { store.answerPackage(prompt, accept: false) }
                .buttonStyle(RokanButtonStyle(kind: line == nil ? .primary : .secondary))
                .keyboardShortcut(.defaultAction)
                .focusRing(true, theme: theme, radius: CGFloat(theme.metrics.radius))
                .accessibilityIdentifier("package-cancel")
            Button(text.action) { store.answerPackage(prompt, accept: true) }
                .buttonStyle(RokanButtonStyle(kind: line == nil ? .secondary : .primary))
                .accessibilityIdentifier("package-confirm")
        }
    }
}

struct PackageControls: View {
    let package: Package
    let installer: Installer?
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if let installer {
            let checking = store.checking(package)
            let check = store.packageCheck(package)
            let update = check?.version.available != nil
            let labels = packageLabels(package: package, installer: installer, action: .update, check: check,
                                       time: check?.shortTime, source: .system, checking: checking)
            HStack {
                if checking {
                    Spinner()
                    Text(labels.checkTitle)
                } else {
                    if let version = labels.version, let time = labels.checked {
                        Text(version).rokanTooltip(time)
                            .foregroundStyle(settings.theme.color(update ? .text : .textTertiary))
                    }
                    Button {
                        store.requestPackage(package, action: update ? .update : .check)
                    } label: {
                        if update { Text(labels.updateTitle) }
                        else { Label(labels.checkTitle, icon: .arrowClockwise) }
                    }
                    .buttonStyle(RokanButtonStyle(kind: update ? .secondary : .text, size: .compact))
                    .disabled(store.refused(.package(package: package)))
                    .accessibilityIdentifier(update ? "package-update" : "package-check")
                }
            }.font(Font(settings.theme.font(.small))).fixedSize()
        }
    }
}

private struct PackageSuccess: View {
    let title: String
    var detail: String?
    let backup: String?
    let dismiss: @MainActor () -> Void
    @Environment(\.pasteboard) private var pasteboard

    var body: some View {
        PanelBanner(title: title, detail: detail, symbol: .check, buttons: backup.map { path in
            [BannerButton(title: L("ui-files-copy-path")) { pasteboard.copy(path) }]
        } ?? [], dismiss: dismiss)
    }
}

struct InstallView: View {
    @Environment(ManageStore.self) private var store
    @Environment(\.pasteboard) private var pasteboard
    @State private var showOutput = false

    var body: some View {
        let text = store.installOutput.text
        switch store.installBanner {
        case .running(let title, let detail):
            PanelBanner(title: title, detail: detail, progress: true)
            if store.installOutput.truncated { Text(L("ui-cert-truncated")) }
            PanelOutput(text: text)
        case .done(let title, let detail, let backup):
            PackageSuccess(title: title, detail: detail, backup: backup, dismiss: store.dismissInstall)
        case .failed(let title, let detail, let button, let togglesOutput, let showsOutput, let command):
            PanelBanner(title: title, detail: detail, alert: true, buttons: [BannerButton(title: button) {
                if togglesOutput { showOutput.toggle() } else { store.retryPackage() }
            }]).disabled(!togglesOutput && store.installation.map { store.refused(.package(package: $0.package)) } == true)
            if let command {
                PanelOutput(text: command)
                Button { pasteboard.copy(command) } label: { Label(L("ui-copy-command"), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
            } else if showOutput {
                SiteOutput(text: text) { showOutput = false }
            } else if showsOutput && !text.isEmpty {
                PanelOutput(text: text)
            }
        case nil: EmptyView()
        }
    }
}

struct SiteMenu: View {
    let detail: SiteDetail
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    var body: some View {
        RokanMenu {
            MenuEntry(title: L("ui-stats-view"), icon: .listBullets) {
                Task { await store.showStats(for: store.selectedSite, range: store.stats.range) }
            }
            MenuEntry(title: L("manage-issue-start") + "…", icon: .plus) { store.openSiteOrder() }
            MenuEntry(title: L("ui-site-history") + "…", icon: .clockCounterClockwise) { store.sitePrompt = .init(detail, .history) }
            MenuEntry.separator
            MenuEntry(title: L("ui-delete") + "…", icon: .trash, enabled: store.canEditSites, danger: true) { store.sitePrompt = .init(detail, .delete) }
        } label: { Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall)).accessibilityLabel(L("ui-more")) }
            .fixedSize()
    }
}

private struct PendingBan: View {
    let result: SiteResult
    @Environment(ManageStore.self) private var store

    var body: some View {
        PanelBanner(title: result.message, alert: true, buttons: [BannerButton(title: L("ui-retry")) { store.retryBan() }])
            .disabled(!store.canEditSites)
        if let output = result.output { DiagnosticOutput(text: output) }
    }
}

struct SiteInspector: View {
    @State private var access = true
    let site: SiteItem
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var domains = true
    @State private var info = true
    @State private var proxies = true
    @State private var files = true
    @State private var certificate = true
    private var theme: Theme { settings.theme }

    var body: some View {
        let detail = store.siteDetail
        HStack(spacing: theme.spacing(1)) {
            if let detail {
                Button { store.editSite(detail) } label: { Label(L("ui-menu-edit") + "…", icon: .pencilSimple) }
                    .accessibilityIdentifier("site-edit").disabled(!store.canEditSites)
                Button {
                    store.editSite(detail, toggle: true)
                } label: { Label(L(detail.enabled ? "ui-site-disable" : "ui-site-enable"), icon: detail.enabled ? .pause : .play) }.accessibilityIdentifier(detail.enabled ? "site-disable" : "site-enable").disabled(!store.canEditSites)
            } else if site.name == nil {
                Button { Task { await store.openConfig(site.file) } } label: { Label(L("ui-site-edit-config") + "…", icon: .pencilSimple) }
                    .accessibilityIdentifier("site-config").disabled(!store.canEditFiles)
            }
            Button(action: store.showSiteLog) { Label(L("ui-manage-logs"), icon: .textAlignLeft) }.accessibilityIdentifier("site-logs").disabled(store.sitePane.log == nil)
            Spacer(minLength: 0)
        }.buttonStyle(RokanButtonStyle(kind: .secondary)).padding(theme.spacing(2))
        if let config = detail?.settings {
            if let result = store.siteResult, result.banPending, config.name == store.savedName {
                PendingBan(result: result)
            }
            PanelShell(title: L("ui-site-access"), embedded: true, expanded: $access) {} content: {
                VStack(spacing: 0) {
                    line("ui-site-limit", config.limit.map {
                        L("ui-sec-limit-summary", ["rate": String($0.rate), "burst": String($0.burst)])
                    } ?? L("ui-site-off"))
                    line("ui-sec-limit", config.ban.map {
                        L("ui-sec-ban-summary", ["count": String($0.maxretry), "seconds": String($0.findtime), "duration": securityDuration(seconds: $0.bantime)])
                    } ?? L("ui-site-off"))
                    let origin = switch config.origin {
                    case .cloudflare: "Cloudflare"
                    case .custom: L("ui-sec-custom")
                    case nil: L("ui-sec-direct")
                    }
                    line("ui-sec-origin", origin).rokanTooltip(config.origin == nil ? L("ui-tip-origin-direct") : "")
                }.padding(.horizontal, theme.spacing(3))
            }
        }
        if let detail, detail.settings.https == nil, !detail.settings.users.isEmpty {
            PanelBanner(title: L(store.pendingSites[detail.settings.name] == nil ? "ui-site-plain" : "ui-issue-plain"), alert: true)
        }
        if let detail, detail.settings.https == nil, let job = store.pendingSites[detail.settings.name] {
            if job.conflict {
                PanelBanner(title: L("ui-issue-site-conflict"), symbol: .warning, alert: true,
                            buttons: [BannerButton(title: L("ui-issue-site-edit"), action: store.openSiteOrder)])
            } else if let id = job.undeployed, store.undeployed[id] != nil {
                PanelBanner(title: store.deploymentFailure(job), detail: L("ui-issue-site-failed"), symbol: .warning, alert: true,
                            buttons: [BannerButton(title: L(job.retryKey), action: store.openSiteOrder)])
                    .disabled(store.refused(.issue(staging: false)))
            } else {
                PanelBanner(title: L(job.kept ? "ui-issue-kept" : "ui-issue-site-incomplete"),
                            buttons: [BannerButton(title: L("ui-issue-resume"), action: store.openSiteOrder)])
            }
        }
        if site.name == nil {
            Text(L("ui-site-manual-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, theme.spacing(3))
        }
        PanelShell(title: L("ui-cert-domains"), meta: String(site.domains.count), embedded: true, expanded: $domains, expansionRows: site.domains.count) {} content: {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(site.domains.indices, id: \.self) { i in
                    Text(verbatim: site.domains[i]).font(Font(theme.font(.mono))).textSelection(.enabled)
                        .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h24), alignment: .leading)
                        .modifier(ExpansionRow(index: i))
                }
            }.padding(.horizontal, theme.spacing(3))
        }
        PanelShell(title: L("ui-sites"), embedded: true, expanded: $info) {} content: {
            VStack(spacing: 0) {
                if detail != nil {
                    line("ui-site-type", site.typeText)
                    line("ui-manage-status", site.conditionText)
                }
                line("ui-site-listen", site.listen.joined(separator: ", "), mono: true)
                if let detail {
                    if let tls = detail.settings.https {
                        line("ui-site-redirect-https", L(tls.redirect ? "ui-site-on" : "ui-site-off"))
                        KeyValueLine(title: "HTTP/2", value: L(tls.http2 ? "ui-site-on" : "ui-site-off"), identifier: "site-http2")
                    }
                    line("ui-site-password", L(detail.settings.users.isEmpty ? "ui-site-off" : "ui-site-on"))
                }
                if let target = site.target, detail?.settings.kind != .proxy {
                    KeyValueLine(title: siteTargetLabel(site: site), value: target, mono: true, identifier: "site-target-value")
                }
            }.padding(.horizontal, theme.spacing(3))
        }
        if let rows = detail?.settings.proxies, !rows.isEmpty {
            PanelShell(title: L("ui-site-forward"), meta: String(rows.count), embedded: true, expanded: $proxies, expansionRows: rows.count) {} content: {
                ForEach(rows.indexed, id: \.element.path) { index, row in
                    HStack(spacing: theme.spacing(1)) {
                        Text(row.path).rokanTooltip(row.path, when: .truncated)
                        Spacer(minLength: 0)
                        Text(row.target).truncationMode(.middle).rokanTooltip(row.target, when: .truncated).foregroundStyle(theme.color(.textSecondary))
                        if row.websocket { Mark(text: "WebSocket").fixedSize() }
                    }.lineLimit(1).font(Font(theme.font(.mono))).frame(height: CGFloat(theme.metrics.h32))
                        .padding(.horizontal, theme.spacing(3))
                        .modifier(ExpansionRow(index: index))
                }
            }
        }
        if let tls = site.tls {
            PanelShell(title: L("ui-cert-file"), embedded: true, expanded: $certificate) {} content: {
                VStack(spacing: 0) {
                    if let item = store.sitePane.cert {
                        HStack(spacing: theme.spacing(2)) {
                            Text(L("ui-cert-file")).foregroundStyle(theme.color(.textTertiary)).layoutPriority(1)
                            Spacer(minLength: 0)
                            let name = certPrimaryName(cert: item)
                            Button(name) { store.showSiteCert() }
                                .buttonStyle(.link).truncationMode(.middle).rokanTooltip(name, when: .truncated)
                                .accessibilityLabel(L("ui-cert-file")).accessibilityValue(name)
                                .accessibilityIdentifier("site-certificate")
                        }.font(Font(theme.font(.body))).lineLimit(1).frame(height: CGFloat(theme.metrics.h28))
                        line("ui-cert-issuer", item.issuer)
                        line("ui-cert-expiry", certSiteExpiry(cert: item))
                    }
                    if !tls.path.isEmpty { line("ui-site-cert-path", tls.path, mono: true) }
                }.padding(.horizontal, theme.spacing(3))
            }
        }
        PanelShell(title: L("ui-panel-files"), embedded: true, expanded: $files) {} content: {
            VStack(spacing: 0) {
                line("ui-site-config", site.file, mono: true)
                if let path = site.accessLog { line("ui-site-log", path, mono: true) }
                if let last = detail?.history.first { line("ui-site-modified", manageTime(stamp: last.at)) }
                if let detail {
                    HStack {
                        Text(L("ui-site-history")).foregroundStyle(theme.color(.textTertiary))
                        Spacer()
                        Button(L("ui-site-view-history")) { store.sitePrompt = .init(detail, .history) }
                            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                    }.frame(height: CGFloat(theme.metrics.h28))
                }
                if site.name == nil {
                    line("ui-container-location", L("ui-site-line", ["line": String(site.line)]))
                    line("ui-site-others", site.siblings.isEmpty ? L("ui-shortcut-none") : site.siblings.joined(separator: ", "))
                }
            }.padding(.horizontal, theme.spacing(3))
        }
    }

    private func line(_ key: String, _ value: String, mono: Bool = false) -> some View {
        KeyValueLine(title: L(key), value: value, mono: mono, identifier: key)
    }
}
