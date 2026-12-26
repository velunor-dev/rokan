// Swift owns form bindings and file handles. Keep the one-use retry key in the current sheet and out of snapshots.
// Text typed, pasted or read into a certificate chain is refused there if it holds a private key, before it is shown
// or sent. A request that has not started belongs to the form, which gets its values once.
import Foundation
import Observation
import RokanCore

extension SiteDetail {
    public var removableRoot: String? { RokanCore.removableRoot(detail: self) }
}

@MainActor @Observable public final class SiteDraft: Identifiable {
    public let original: SiteDetail?
    let editor: SiteEditor
    fileprivate var revision = 0

    private func patch(_ change: SiteEdit) {
        editor.edit(change: change)
        revision += 1
    }

    private func listen() {
        patch(.listen(http: http, https: https, port: port, binding: binding, issue: issueCertificate,
                      redirect: redirectTLS, hsts: hsts, http2: http2))
    }

    private func routes() {
        patch(.routes(kind: kind, proxies: proxies, rules: rules, root: root, index: index, redirect: redirect))
    }

    private func limits() {
        patch(.limits(limited: limited, rate: rate, burst: burst, ban: banning ? ban : nil,
                      proxied: proxied, custom: customProxy, ranges: ranges))
    }

    func clearPasswords() {
        for i in users.indices where users[i].password != nil { users[i].password = nil }
    }

    public var name = "" {
        didSet {
            patch(.name(text: name))
            let next = renameSite(old: oldValue, name: name, root: root)
            if root != next { root = next }
        }
    }
    public var kind = SiteType.proxy { didSet { routes() } }
    public var domains = "" { didSet { patch(.domains(text: domains)) } }
    public var http = "80" { didSet { listen() } }
    public var https = false { didSet { listen() } }
    public var port = "443" { didSet { listen() } }
    public var issueCertificate = false { didSet { listen() } }
    public var requestsCertificate: Bool { original == nil && https && issueCertificate }
    public var binding: CertRef? {
        didSet { if binding != nil && issueCertificate { issueCertificate = false } else { listen() } }
    }
    public var redirectTLS = true { didSet { listen() } }
    public var hsts = false { didSet { listen() } }
    public var http2 = true { didSet { listen() } }
    public var proxies = [SiteProxy(path: "/", target: "", websocket: false)] { didSet { routes() } }
    public var root = "/var/www/" { didSet { routes() } }
    public var index = "index.html index.htm" { didSet { routes() } }
    public var redirect = SiteRedirect(target: "", permanent: true, keepPath: true) { didSet { routes() } }
    public var rules: [SiteRule] = [] { didSet { routes() } }
    public var users: [SiteUser] = [] { didSet { patch(.users(names: users.map(\.name), provided: users.map { $0.password?.isEmpty == false })) } }
    #if canImport(RokanMock)
    public var previewSecurity = false
    #endif
    public var proxied = false { didSet { limits() } }
    public var customProxy = false { didSet { limits() } }
    public var ranges = "" { didSet { limits() } }
    public var banning = false { didSet { limits() } }
    public var ban = SiteBan(maxretry: 30, findtime: 60, bantime: 3600) { didSet { limits() } }
    public var limited = false { didSet { limits() } }
    public var rate = "20" { didSet { limits() } }
    public var burst = "40" { didSet { limits() } }
    public var stats = true { didSet { patch(.stats(enabled: stats)) } }
    public var custom = "" { didSet { patch(.custom(text: custom)) } }
    public var failureTitle: String?
    public var message: String?
    public var output: String?
    public var conflict = false

    public init(_ detail: SiteDetail? = nil) {
        editor = siteEditor(original: detail)
        original = detail
        guard let row = detail?.settings else { return }
        name = row.name
        kind = row.kind
        domains = row.domains.joined(separator: "\n")
        http = row.http.map(String.init) ?? ""
        if let tls = row.https {
            https = true
            port = String(tls.port)
            binding = tls.cert
            redirectTLS = tls.redirect
            hsts = tls.hsts
            http2 = tls.http2
        }
        proxies = row.proxies
        root = row.root ?? "/var/www/" + name
        index = row.index.joined(separator: " ")
        if let target = row.redirect { redirect = target }
        rules = row.rules
        users = row.users
        if let limit = row.limit {
            limited = true
            rate = String(limit.rate)
            burst = String(limit.burst)
        }
        proxied = row.origin != nil
        if case .custom(let addresses) = row.origin {
            customProxy = true
            ranges = addresses.joined(separator: "\n")
        }
        if let settings = row.ban { banning = true; ban = settings }
        stats = row.stats
        custom = row.custom
    }

    #if canImport(RokanMock)
    public var settings: SiteSettings { editor.settings() }
    #endif

    public var proxyExample: String {
        guard let proxy = proxies.first, let url = URLComponents(string: proxy.target), url.host != nil else { return "" }
        _ = revision
        return editor.proxyExample(hasPath: !url.path.isEmpty)
    }

    public func uncovered(by cert: CertItem) -> [String] {
        _ = domains
        return editor.uncovered(names: cert.dnsNames ?? cert.names)
    }
}

@MainActor @Observable public final class ConfigDraft: Identifiable {
    public var file: SiteFile { didSet { line = nil } }
    public var line: UInt32?
    public var message: String?
    public var output: String?
    public var conflict = false
    public var impact: String?
    init(_ file: SiteFile, sites: [SiteItem]) {
        self.file = file
        impact = siteImpact(file: file, sites: sites)
    }
}

@MainActor @Observable public final class CertificateDraft: Identifiable {
    var ticket: UInt64 = 0
    public let replacing: CertItem?
    private var shownChain = ""
    public var chain: String {
        get { shownChain }
        set {
            if privatePem(text: newValue) {
                shownChain = ""
                keyError = false
                message = L("manage-cert-chain")
            } else { shownChain = newValue }
        }
    }
    public let key = SecretBuffer()
    public var message: String?
    public var output: String?
    public var keyError = false
    public var uncovered: [String] = []
    public fileprivate(set) var submitting = false
    fileprivate let retryKey = SecretBuffer()

    public init(replacing: CertItem? = nil) { self.replacing = replacing }

    public func clear() {
        key.clear()
        retryKey.clear()
        uncovered = []
    }

    public func read(_ path: String, privateKey: Bool) {
        keyError = privateKey
        message = nil
        output = nil
        retryKey.clear()
        uncovered = []
        if privateKey { key.clear() } else { chain = "" }
        do {
            let text = try readUpload(path: path)
            if privateKey { key.value = text } else { chain = text }
        } catch { message = ManageIssue(error).message }
    }
}

extension CertItem {
    public var rokanID: String? {
        if case .rokan(let id) = binding { id } else { nil }
    }
}

extension ManageStore {
    public struct SitePrompt: Identifiable {
        public enum Action { case disable, delete, history, edited, missing }
        public let id = UUID()
        public let detail: SiteDetail
        public let action: Action
        public init(_ detail: SiteDetail, _ action: Action) { self.detail = detail; self.action = action }
    }

    public func newSite() {
        if model.requestNewSite() { siteDraft = SiteDraft() }
        updateSnapshot()
    }

    @discardableResult public func answerPackage(_ prompt: PackagePrompt, accept: Bool) -> ManageWork {
        started(model.answerPackage(ticket: prompt.ticket, accept: accept))
    }

    public var canEditFiles: Bool { sites?.permissions.files == true }
    public var canEditSites: Bool { sites?.permissions.form == true && !refused(.site) }
    public func filterSites(manual: Bool?, query: String) {
        _ = started(model.filterSites(manual: manual, query: query))
    }

    public func selectSite(_ row: SiteItem) async { await wait(started(model.selectSite(site: row))) }

    public func dismissSavedSite() {
        model.dismissSavedSite()
        updateSnapshot()
    }

    public func check(_ draft: SiteDraft) -> [SiteField: String] {
        _ = (draft.revision, snapshot)
        return Dictionary(grouping: model.checkDraft(editor: draft.editor), by: \.field)
            .mapValues { $0.map(\.message).joined(separator: "\n") }
    }

    public func editSite(_ detail: SiteDetail, toggle: Bool = false) {
        guard canEditSites, siteDetail == detail else { return }
        switch selectedSite?.condition {
        case .edited: sitePrompt = SitePrompt(detail, .edited)
        case .missing: sitePrompt = SitePrompt(detail, .missing)
        default:
            if !toggle { siteDraft = SiteDraft(detail) }
            else if detail.enabled { sitePrompt = SitePrompt(detail, .disable) }
            else { changeSite(detail, .enable) }
        }
    }

    private func finishEdit(_ work: ManageWork, apply: @escaping (EditResult) -> Void) -> Task<Void, Never> {
        savingSite = true
        _ = started(work)
        let ticket = generation
        return Task {
            await wait(work)
            guard generation == ticket else { return }
            savingSite = false
            apply(model.editResult(work: work))
        }
    }

    @discardableResult public func saveSite(_ draft: SiteDraft) -> Task<Void, Never>? {
        guard siteDraft === draft, canEditSites, check(draft).isEmpty else { return nil }
        #if canImport(RokanMock)
        if let siteFailure { model.sampleFailure(error: siteFailure); self.siteFailure = nil }
        #endif
        let work = model.saveSite(editor: draft.editor, users: draft.users)
        draft.clearPasswords()
        let issuing = draft.requestsCertificate
        if issuing { siteDraft = nil }
        return finishEdit(work) { [self] result in
            guard siteDraft === draft || (issuing && siteDraft == nil) else { return }
            if issuing && result.failure != nil { siteDraft = draft }
            if let failure = result.failure {
                draft.failureTitle = failure.title
                draft.message = failure.message
                draft.output = failure.output
                draft.conflict = failure.conflict
            } else if result.saved != nil { siteDraft = nil }
        }
    }

    public func openSiteOrder() {
        let left = model.openSiteOrder()
        updateSnapshot()
        guard left != .shown, let siteDetail else { return }
        editSite(siteDetail)
        guard case .bind(let id, let site) = left, let siteDraft else { return }
        siteDraft.https = true
        siteDraft.binding = .rokan(id: id)
        siteDraft.port = String(site.port)
        siteDraft.redirectTLS = site.redirect
        siteDraft.hsts = site.hsts
        siteDraft.http2 = site.http2
    }

    public func rereadSite(_ draft: SiteDraft) async {
        guard siteDraft === draft, draft.conflict else { return }
        guard let name = draft.original?.settings.name, let row = sites?.sites.first(where: { $0.name == name }) else { return }
        await selectSite(row)
        if siteDraft === draft, let siteDetail, siteDetail.settings.name == name { siteDraft = SiteDraft(siteDetail) }
    }

    @discardableResult public func retryBan() -> ManageWork? {
        guard let result = siteResult else { return nil }
        return started(model.retryBan(name: savedName, revision: result.revision))
    }

    @discardableResult public func changeSite(_ detail: SiteDetail, _ change: SiteChange) -> ManageWork {
        sitePrompt = nil
        return started(model.changeSite(name: detail.settings.name, revision: detail.revision, change: change))
    }

    public func openConfig(_ path: String) async {
        await wait(started(model.openConfig(path: path)))
        if let file = model.configFile(), file.path == path { configEditor = ConfigDraft(file, sites: sites?.sites ?? []) }
    }

    @discardableResult public func saveConfig(_ draft: ConfigDraft, backup: String? = nil) -> Task<Void, Never>? {
        guard configEditor === draft else { return nil }
        let change = backup.map { FileChange.restore(backup: $0) } ?? .save(content: draft.file.content)
        return finishEdit(model.saveConfig(path: draft.file.path, digest: draft.file.digest, change: change)) { [self] result in
            guard configEditor === draft else { return }
            if let failure = result.failure {
                draft.message = failure.message
                draft.output = failure.output
                draft.line = failure.line
                draft.conflict = failure.conflict
            } else if result.saved != nil { configEditor = nil }
        }
    }

    public func allowSitePorts() async {
        guard let ports = siteResult?.closedPorts else { return }
        await wait(started(model.openSitePorts(ports: ports)))
    }

    public func restoreSites() { _ = started(model.restoreSites()) }
    public func allowSELinux() { _ = started(model.allowSelinux()) }

    public func packageCheck(_ package: Package) -> PackageCheck? {
        model.packageCheck(package: package)
    }

    public func checking(_ package: Package) -> Bool {
        installation?.package == package && installation?.checking == true
    }

    @discardableResult public func requestPackage(_ package: Package, action: PackageAction) -> ManageWork {
        started(model.requestPackage(package: package, action: action))
    }

    public func retryPackage() { _ = started(model.retryPackage()) }

    public func dismissInstall() { model.dismissInstall(); updateSnapshot() }
    public func dismissInclude() { model.dismissInclude(); updateSnapshot() }

    #if canImport(RokanMock)
    public func sampleInstall(_ chunk: InstallChunk) { model.sampleInstall(chunk: chunk); updateSnapshot() }
    #endif

    @discardableResult public func submit(_ draft: CertificateDraft, confirm: Bool = false) -> Task<Void, Never>? {
        guard upload === draft, let key = (confirm ? draft.retryKey : draft.key).take() else { return nil }
        let chain = draft.chain
        draft.clear()
        draft.message = nil
        draft.output = nil
        #if canImport(RokanMock)
        if let siteFailure { model.sampleFailure(error: siteFailure); self.siteFailure = nil }
        uploadConfirmed = confirm
        #endif
        if !confirm { draft.retryKey.value = key }
        let work = started(model.submitUpload(ticket: draft.ticket, chain: chain, key: key, confirm: confirm))
        draft.submitting = true
        return Task {
            await wait(work)
            draft.submitting = false
            guard upload === draft, let result = model.uploadState(), result.ticket == draft.ticket else {
                draft.clear()
                return
            }
            if let id = result.saved {
                upload = nil
                siteDraft?.binding = .rokan(id: id)
                certResult = result.message
            } else {
                draft.message = result.message.map { chainRejection(problem: result.problem, message: $0, chain: chain) }
                draft.output = result.output
                draft.keyError = result.problem == .key
                draft.uncovered = result.uncovered
                if result.uncovered.isEmpty { draft.retryKey.clear() }
            }
        }
    }

    public func uploadedAt(_ id: String) async -> UInt64? {
        await model.certUploadedAt(id: id)
    }

    public func deleteCertificate(_ cert: CertItem) async {
        guard deletingCert == cert, let id = cert.rokanID else { return }
        deletingCert = nil
        await wait(started(model.deleteCertificate(id: id)))
        if issue == nil { certResult = nil }
    }
}

@MainActor @Observable public final class CertOrder {
    public var domains = "" { didSet { if domains != oldValue { validate() } } }
    public var email = "" { didSet { if email != oldValue { validate() } } }
    public var staging = false
    public var dns = false
    public var provider = DnsMode.manual
    public var site: IssueSite? { didSet { updateFlags() } }
    public var renew: String?
    public var state: IssueState? { didSet { updateFlags() } }
    public var records: [DnsRecord] = []
    public var pending = false
    public var checking = false
    fileprivate var ticket: UInt64 = 0
    public var message: String? { didSet { if (message == nil) != (oldValue == nil) { updateFlags() } } }
    public var observing = false
    public var deploying: String? { didSet { if oldValue != deploying { updateFlags() } } }

    public init() {}

    private var check = checkOrder(domains: "", email: "")
    private func validate() {
        check = checkOrder(domains: domains, email: email)
    }

    public var names: [String] { check.names }
    public var wildcard: Bool { check.wildcard }
    public var problem: String? { check.problem }
    public var validation: DnsMode? { dns || wildcard ? provider : nil }
    public var request: IssueRequest {
        orderRequest(domains: domains, email: email, staging: staging, dns: dns, provider: provider, renew: renew, site: site)
    }

    private var flags = orderFlags(state: nil, site: false, failed: false, deploying: nil)
    private func updateFlags() {
        flags = orderFlags(state: state, site: site != nil, failed: message != nil, deploying: deploying)
    }
    public func progress(issued: CertItem?, unsaved: Bool) -> OrderProgress {
        orderProgress(job: OrderJob(ticket: ticket, request: names.isEmpty ? nil : request, state: state, records: records,
                                    pending: pending, checking: checking, observing: observing, message: message, deploying: deploying),
                      issued: issued, unsaved: unsaved)
    }
    public var finished: Bool { flags.finished }
    public var undeployed: String? { flags.undeployed }
    public var retryKey: String { flags.retryKey }
    public var kept: Bool { flags.kept }
    public var bindingSite: Bool { flags.bindingSite }
    public var conflict: Bool { flags.conflict }
}

extension CertItem {
    public func confirmRenewal(at now: UInt64) -> Bool {
        earlyRenewal(before: notBefore, after: notAfter, now: now)
    }
}

extension ManageStore {
    public enum OrderConfirmation: Identifiable {
        case renew(CertItem), replace(CertItem)
        public var id: String {
            switch self { case .renew: "renew"; case .replace: "replace" }
        }
    }

    public var activeOrder: Bool { order?.state != nil && order?.finished == false }

    func syncOrders() {
        let pane = model.orderState()
        func bind(_ row: OrderJob) -> CertOrder {
            let key = NSNumber(value: row.ticket)
            let known = orderBindings.object(forKey: key)
            let job = known ?? CertOrder()
            orderBindings.setObject(job, forKey: key)
            job.ticket = row.ticket
            if known == nil || row.state != nil, let input = row.request {
                job.domains = input.domains.joined(separator: "\n")
                job.email = input.email ?? ""
                job.staging = input.staging
                job.dns = input.dns != nil
                job.provider = input.dns ?? .manual
                job.renew = input.renew
                job.site = input.site
            }
            job.state = row.state
            job.pending = row.pending
            job.checking = row.checking
            job.observing = row.observing
            job.records = row.records
            job.message = row.message
            job.deploying = row.deploying
            return job
        }
        pendingSites = pane.sites.mapValues { bind($0) }
        undeployed = pane.retries.mapValues { bind($0) }
        order = pane.current.map { bind($0) }
        showOrder = pane.visible && (section == .sites || section == .certs)
    }

    public func setOrderVisible(_ job: CertOrder, _ visible: Bool) {
        guard order === job else { return }
        model.showOrder(ticket: job.ticket, visible: visible)
        updateSnapshot()
    }

    public func closeOrder() {
        if let order { model.closeOrder(ticket: order.ticket); updateSnapshot() }
    }

    public func reviseOrder(_ job: CertOrder) { model.reviseOrder(ticket: job.ticket); updateSnapshot() }

    public func retryDNS(_ id: String) { _ = started(model.retryDns(cert: id)) }
    public func requestCertificate() { model.requestCertificate(); updateSnapshot() }

    @discardableResult public func requestRenewal(_ cert: CertItem, confirmed: Bool = false) -> ManageWork? {
        guard selectedCert == cert else { return nil }
        if confirmed {
            guard case .renew(let shown) = orderConfirmation, shown == cert else { return nil }
        } else if cert.confirmRenewal(at: UInt64(now.timeIntervalSince1970)) {
            orderConfirmation = .renew(cert)
            return nil
        }
        orderConfirmation = nil
        return started(model.requestRenewal(cert: cert, confirmed: confirmed))
    }

    public func deploymentFailure(_ job: CertOrder, renewal: Bool = false) -> String {
        guard case .issued(_, let fault) = job.state else { return L("manage-issue-deployment") }
        return model.deploymentFailure(reason: fault, renewal: renewal)
    }

    @discardableResult public func startOrder(_ job: CertOrder, production: Bool = false) -> ManageWork? {
        guard order === job else { return nil }
        var input = job.request
        if production { input.staging = false }
        return started(model.startOrder(ticket: job.ticket, input: input))
    }

    @discardableResult public func retryDeployment(_ job: CertOrder) -> ManageWork? {
        guard let id = job.undeployed else { return nil }
        return started(model.retryDeployment(ticket: job.ticket, cert: id))
    }

    @discardableResult public func continueOrder(_ job: CertOrder, force: Bool = false, abort: Bool = false) -> ManageWork {
        started(model.continueOrder(ticket: job.ticket, force: force, abort: abort))
    }
}

#if canImport(RokanMock)
extension ManageStore {
    func receiveOrder(_ state: IssueState, pending: Bool = false, request: IssueRequest? = nil) {
        model.sampleOrder(state: state, pending: pending, request: request)
        updateSnapshot()
    }

    public func previewIssued(_ cert: CertItem) {
        guard var view = certs, let index = view.certs.firstIndex(where: { $0.origin == .uploaded }) else { return }
        view.certs[index] = cert
        certs = view
        certPane.selected = UInt32(index)
    }

    public func previewPendingBan() async {
        guard var view = sites, let i = view.sites.firstIndex(where: { $0.domains.contains("api.example.com") }) else { return }
        await selectSite(view.sites[i])
        guard var detail = siteDetail else { return }
        detail.settings.domains = ["shop.example.com"]
        detail.settings.limit = SiteLimit(rate: 20, burst: 40)
        detail.settings.ban = SiteBan(maxretry: 30, findtime: 60, bantime: 3600)
        detail.settings.origin = .cloudflare
        view.sites[i].domains = detail.settings.domains
        sites = view
        sitePane.detail = detail
        previewSaved(SiteResult(banPending: true, applied: false, message: L("manage-ban-rejected"),
                                output: nil, revision: detail.revision, closedPorts: []), name: detail.settings.name)
    }

    public func previewSaved(_ result: SiteResult, name: String) { sitePane.saved = SavedSite(name: name, result: result) }

    public func previewHTTP(_ detail: SiteDetail, order: CertOrder) {
        guard var list = sites, let index = list.sites.firstIndex(where: { $0.name == detail.settings.name }) else { return }
        var row = detail
        row.settings.http = 80
        row.settings.https = nil
        var item = list.sites[index]
        item.domains = row.settings.domains
        item.listen = ["80"]
        item.ports = "80"
        item.tls = nil
        item.days = nil
        item.certStatus = nil
        list.sites[index] = item
        sites = list
        sitePane.detail = row
        order.domains = row.settings.domains.joined(separator: "\n")
        pendingSites[row.settings.name] = order
    }
}
#endif

public extension Package {
    var name: String { packageName(package: self) }
}

@MainActor public extension PackageCheck {
    var shortTime: String { dayTime(seconds: Int64(at.timeIntervalSince1970), withSeconds: false) }
}

@MainActor public extension IncludeState {
    var needsInclude: Bool {
        if case .needed = self { return true }
        return false
    }
}

@MainActor @Observable public final class SiteStatistics {
    public typealias Detail = StatsDetail
    @ObservationIgnored fileprivate var reportVersion: UInt64 = 0
    @ObservationIgnored fileprivate var errorsVersion: UInt64 = 0
    public fileprivate(set) var visible = false
    public fileprivate(set) var row: SiteItem?
    public fileprivate(set) var range = StatsRange.last7
    public var metric = StatsMetric.pv
    public fileprivate(set) var detail = Detail.paths
    public fileprivate(set) var report: SiteStats?
    public fileprivate(set) var errors: [StatsError]?
    public fileprivate(set) var disabled = false
    public internal(set) var failure: ManageStore.Issue?
    public var editing = false
    public var retention = ""
    public fileprivate(set) var saveError: String?

    public var settings: StatsSettings? { checkRetention(text: retention) }

    public var message: String? {
        statsMessage(failed: failure != nil, manual: row != nil && row?.name == nil,
                     empty: report?.totals.requests == 0, disabled: disabled)
    }
}

extension StatsDetail: CaseIterable {
    public static var allCases: [Self] { [.paths, .referrers, .ips, .countries, .clients, .statuses, .errors, .slow] }
}

extension ManageStore {
    func syncStats() {
        let pane = model.statsState()
        stats.visible = pane.visible
        stats.saveError = pane.saveError
        if !pane.editing { stats.editing = false }
        stats.row = pane.row
        stats.range = pane.range
        stats.detail = pane.detail
        stats.failure = pane.failure
        stats.disabled = pane.disabled
        let version = snapshot.statsVersion
        if stats.reportVersion != pane.reportVersion {
            let report = model.currentReport()
            guard model.state().statsVersion == version else { return }
            stats.report = report
            stats.reportVersion = pane.reportVersion
        }
        if stats.errorsVersion != pane.errorsVersion {
            let errors = model.currentErrors()
            guard model.state().statsVersion == version else { return }
            stats.errors = errors
            stats.errorsVersion = pane.errorsVersion
        }
    }

    public func hideStats() {
        model.hideStats()
        stats.visible = false
    }

    public func showStats(for row: SiteItem?, range: StatsRange) async {
        await wait(started(model.showStats(row: row, range: range)))
    }

    public func showStatsDetail(_ detail: SiteStatistics.Detail) async {
        await wait(started(model.showStatsDetail(detail: detail)))
    }

    public func editStatsSite() async {
        guard let row = stats.row else { return }
        await selectSite(row)
        if stats.visible, stats.row == row, selectedSite == row, let siteDetail { editSite(siteDetail) }
    }

    public func openStatsSettings() async {
        let target = stats
        await wait(started(model.openStatsSettings()))
        guard target === stats else { return }
        let pane = model.statsState()
        stats.retention = pane.retention
        stats.saveError = pane.saveError
        stats.editing = pane.editing
    }

    @discardableResult public func saveStatsSettings() -> Task<Void, Never>? {
        guard stats.editing else { return nil }
        let target = stats
        let work = started(model.saveStatsSettings(text: stats.retention))
        return Task {
            await wait(work)
            guard stats === target else { return }
            let pane = model.statsState()
            stats.editing = pane.editing
            stats.saveError = pane.saveError
            if !pane.editing { await refresh() }
        }
    }
}
