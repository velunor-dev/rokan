// Certificate refreshes publish another snapshot. Keep the page load identity independent of the certificate list.
// The panes of the model name rows by their index in the list the store holds. Probes replace a list
// without the model, so an index may have no row.
// Leaving a page drops the wait for its work, not the work.
// JobOutput keeps the first bytes of a character apart until the rest arrives, so its text only ever grows or loses its front.
import Foundation
import Observation
import RokanCore

extension ManageIssue {
    public init(_ error: Error, action: String = "") {
        if let failure = error as? ManageFailure { self = manageIssue(error: failure, action: action) }
        else if case AppError.Failed(let text) = error { self.init(message: text, action: action, detail: nil) }
        else { self.init(message: error.localizedDescription, action: action, detail: nil) }
    }
}

extension CronSource {
    @MainActor public var title: String { cronSourceTitle(source: self) }
}

extension ServiceQuestion: Identifiable { public var id: UInt64 { ticket } }
extension CronEditor: Identifiable { public var id: UInt64 { ticket } }
extension CronHistory: Identifiable { public var id: UInt64 { ticket } }

@MainActor @Observable public final class ManageStore: SnapshotStore<ManageSnapshot> {
    public typealias Section = ManageSection
    public typealias Issue = ManageIssue

    public typealias Confirmation = ServiceQuestion
    public typealias Editor = CronEditor
    public typealias History = CronHistory
    public typealias Job = ScheduleJob

    let model: ManageModel
    let installer: Plugins
    public private(set) var plugins: PluginsState
    var generation = 0
    private var localIssue: Issue?
    public var issue: Issue? {
        get { localIssue ?? snapshot.issue }
        set {
            localIssue = newValue
            if snapshot.issue != nil { model.dismissIssue(); updateSnapshot() }
        }
    }
    public var inspectorVisible = false
    public var inspectorError: Bool {
        inspectorVisible && (section == .services || section == .cron) && issue?.action.isEmpty == false
    }
    public var userIssue: Issue? { snapshot.userIssue }
    public var sections: [Section] { snapshot.sections }
    public var jump: (host: String, section: Section)?
    public private(set) var firewall: FirewallView?
    private var protection: GuardState
    private var pane: SecurityPane
    public var security: SecurityState? { pane.state }
    public var link: SshLink? { pane.link }
    public var bans: BanList? { pane.bans }
    public var logins: Logins?
    public private(set) var loginFailure: ManageIssue?
    public private(set) var bannableAttackers = Set<String>()
    public private(set) var clientRanges = Set<String>()
    public var addedSelf: String? { protection.addedSelf }
    public var sshNotice: String? { protection.sshNotice }
    public var securitySheet: SecuritySheet? {
        get { protection.sheet }
        set { model.setSecuritySheet(sheet: newValue); updateSnapshot() }
    }
    public var ruleEditor: RuleDraft?
    public var firewallConfirmation: FirewallQuestion? {
        get { protection.question }
        set { if newValue == nil, let question = firewallConfirmation { _ = answerFirewall(question, accept: false) } }
    }
    public var firewallNotice: FirewallNotice? { protection.notice }
    public var verifyUntil: Date { Date(timeIntervalSince1970: Double(protection.verifyUntil)) }
    public var verifying: String? { protection.verifying }
    public var retryID: String? { protection.retryId }
    public internal(set) var certs: CertView?
    public internal(set) var certPane: CertsPane
    public var selectedCert: CertItem? { Self.row(certs?.certs, certPane.selected) }
    private var renewals: RenewalPane
    public var renewal: RenewalState? { renewals.job }
    public var renewalIssue: String? { renewals.issue }
    public private(set) var renewalOutput = JobOutput()
    public private(set) var installOutput = JobOutput()
    public internal(set) var stats = SiteStatistics()
    public var sites: SitesView?
    public internal(set) var sitePane: SitesPane
    public var selectedSite: SiteItem? { Self.row(sites?.sites, sitePane.selected) }
    public var siteDetail: SiteDetail? { sitePane.detail }
    public var siteResult: SiteResult? { sitePane.saved?.result }
    public var savedName: String { sitePane.saved?.name ?? "" }
    public internal(set) var savingSite = false
    public var siteDraft: SiteDraft? {
        didSet {
            if siteDraft !== oldValue {
                oldValue?.clearPasswords()
                model.bindSite(editor: siteDraft?.editor)
            }
        }
    }
    public var configEditor: ConfigDraft?
    public var sitePrompt: SitePrompt?
    public var order: CertOrder?
    public var showOrder = false
    public var orderConfirmation: OrderConfirmation?
    @ObservationIgnored let orderBindings = NSMapTable<NSNumber, CertOrder>.strongToWeakObjects()
    public internal(set) var pendingSites: [String: CertOrder] = [:]
    public var undeployed: [String: CertOrder] = [:]
    public var upload: CertificateDraft? {
        didSet {
            guard upload !== oldValue else { return }
            if let oldValue {
                oldValue.clear()
                model.cancelUpload(ticket: oldValue.ticket)
            }
            if let upload { upload.ticket = model.beginUpload(replacing: upload.replacing?.rokanID) }
        }
    }
    public var deletingCert: CertItem?
    public var certResult: String?
    private var packages: PackagePane
    public var packagePrompt: PackagePrompt? {
        get { packages.prompt }
        set { if newValue == nil, let prompt = packagePrompt { answerPackage(prompt, accept: false) } }
    }
    public var installation: Installation? { packages.job }
    public var includeBackup: String? { packages.includeBackup }
    public var includeOutput: String? { packages.includeOutput }
    public var rejectedNginxUpdate: String? { packages.rejectedVersion }
    public var installBanner: InstallBanner? { packages.banner }
    #if canImport(RokanMock)
    var siteFailure: ManageFailure?
    var uploadConfirmed = false
    #endif
    public var forceCert: CertItem?
    public var section: Section {
        get { snapshot.section }
        set {
            model.selectSection(section: newValue)
            updateSnapshot()
        }
    }
    public private(set) var services: [Service] = []
    private var service: ServicePane
    public var selected: Service? { service.selected }
    public var detail: ServiceDetail? { service.detail }
    public var pending: Confirmation? {
        get { service.pending }
        set { if newValue == nil, let request = pending { answer(request, false) } }
    }
    private var schedule: CronPane
    public var cron: CronList? { schedule.list }
    public var job: Job? {
        get { schedule.job }
        set { model.selectJob(job: newValue); updateSnapshot() }
    }
    public var editor: Editor? {
        get { schedule.editor }
        set { if newValue == nil, let editor { close(editor) } }
    }
    public var backups: History? {
        get { schedule.history }
        set { if newValue == nil, let backups { close(backups) } }
    }
    public var jobCount: Int { Int(snapshot.counts.first { $0.section == .cron }?.count ?? 0) }
    private var logs: LogPane
    public var filesMode: Bool {
        get { snapshot.filesMode }
        set { model.setFilesMode(on: newValue); updateSnapshot() }
    }
    public private(set) var files: [LogFile] = []
    public var path: String? { logs.path }
    private var bytes = Data()
    public var binaryMessage: String? { logs.binaryMessage == nil ? nil : model.logState().binaryMessage }
    public var loadedBytes: Int { bytes.count }
    public var fileText: String { binaryMessage ?? String(decoding: bytes, as: UTF8.self) }
    #if canImport(RokanMock)
    public var sampleTime: Date? {
        didSet { model.setSampleTime(seconds: sampleTime.map { UInt64($0.timeIntervalSince1970) }) }
    }
    public var followsSettled: Bool {
        !snapshot.following && model.settled() && model.state() == snapshot
    }
    #endif
    public var nowSeconds: Int64 { Int64(now.timeIntervalSince1970) }

    public var now: Date {
        #if canImport(RokanMock)
        sampleTime ?? .now
        #else
        .now
        #endif
    }
    public var interval: JournalInterval {
        get { logs.interval }
        set { model.setJournalFilter(interval: newValue, filter: filter); updateSnapshot() }
    }
    public var filter: JournalFilter {
        get { logs.filter }
        set { model.setJournalFilter(interval: interval, filter: newValue); updateSnapshot() }
    }
    public private(set) var journal: [JournalEntry] = []
    #if canImport(RokanMock)
    func reserveJournalRow() -> UInt {
        journal.reserveCapacity(journal.count + 1)
        return journal.withUnsafeBufferPointer { UInt(bitPattern: $0.baseAddress) }
    }
    #endif
    public var following: Bool { snapshot.following }
    public var truncated: Bool { snapshot.truncated }
    public var earlier: Bool { logs.earlier }
    public private(set) var matches: [String]?

    init(_ model: ManageModel, installer: Plugins, bridge: Bridge) {
        self.model = model
        self.installer = installer
        plugins = PluginsState(model)
        packages = model.packageState()
        renewals = model.renewalState()
        protection = model.guardState()
        pane = model.securityState()
        firewall = model.firewallState()
        service = model.serviceState()
        schedule = model.cronState()
        logs = model.logState()
        sitePane = model.sitesPane(known: 0)
        certPane = model.certsPane(known: 0)
        super.init(bridge, .manage, .settings, read: model.state)
    }

    public func watch(_ connection: String) {
        model.watch(connection: connection)
        clear()
        updateSnapshot()
    }

    public func unwatch() {
        model.unwatch()
        clearWindow()
    }

    func clearWindow() {
        clear()
        super.updateSnapshot()
    }

    private func leaveSection() {
        generation += 1
        savingSite = false
        localIssue = nil
        ruleEditor = nil
        stats = SiteStatistics()
        siteDraft = nil
        configEditor = nil
        sitePrompt = nil
        upload?.clear()
        #if canImport(RokanMock)
        siteFailure = nil
        #endif
        upload = nil
        orderConfirmation = nil
        deletingCert = nil
        certResult = nil
        forceCert = nil
    }

    private func clear() {
        leaveSection()
        plugins.draft?.clear()
        plugins = PluginsState(model)
        installOutput = JobOutput()
        renewalOutput = JobOutput()
        logins = nil
        loginFailure = nil
        bannableAttackers.removeAll()
        clientRanges.removeAll()
        sitePane = model.sitesPane(known: 0)
        sites = sitePane.list
        certPane = model.certsPane(known: 0)
        certs = certPane.list
        syncOrders()
        services = []
        packages = model.packageState()
        renewals = model.renewalState()
        protection = model.guardState()
        pane = model.securityState()
        firewall = model.firewallState()
        service = model.serviceState()
        schedule = model.cronState()
        logs = model.logState()
        files = []
        bytes = Data()
        journal = []
        matches = nil
    }

    override func updateSnapshot() {
        let old = snapshot
        super.updateSnapshot()
        if old.status == .available && (snapshot.status != .available || snapshot.connectionVersion != old.connectionVersion) {
            clear()
        } else if old.section != section || old.filesMode != filesMode {
            leaveSection()
        }
        if old.statsVersion != snapshot.statsVersion { syncStats() }
        if old.guardVersion != snapshot.guardVersion {
            protection = model.guardState()
            if securitySheet != .logins { logins = nil }
        }
        if old.loginVersion != snapshot.loginVersion {
            logins = model.currentLogins()
            loginFailure = model.loginFailure(version: snapshot.loginVersion)
        }
        if old.loginVersion != snapshot.loginVersion || old.securityVersion != snapshot.securityVersion {
            bannableAttackers = logins == nil ? [] : Set(model.bannableAttackers())
        }
        if old.firewallVersion != snapshot.firewallVersion { firewall = model.firewallState() }
        if old.securityVersion != snapshot.securityVersion {
            pane = model.securityState()
            clientRanges = Set(pane.clients)
        }
        let moved = old.section != section || old.status != snapshot.status || old.connectionVersion != snapshot.connectionVersion
        plugins.sync(self, old: old, moved: moved)
        if moved || old.siteVersion != snapshot.siteVersion {
            let next = model.sitesPane(known: sitePane.version)
            if next.version != sitePane.version { sites = next.list }
            sitePane = next
        }
        if moved || old.certVersion != snapshot.certVersion {
            let next = model.certsPane(known: certPane.version)
            if next.version != certPane.version { certs = next.list }
            certPane = next
        }
        if old.serviceVersion != snapshot.serviceVersion, !syncServices() { _ = syncServices() }
        if old.cronVersion != snapshot.cronVersion { schedule = model.cronState() }
        else if old.jobVersion != snapshot.jobVersion { schedule.job = model.selectedJob() }
        if logs.version != snapshot.logVersion || old.filesMode != filesMode, !syncLogs() { _ = syncLogs() }
        if moved || old.packageVersion != snapshot.packageVersion || old.sitesVersion != snapshot.sitesVersion {
            let next = model.packageState()
            if section == .sites, next.draftTicket != nil, next.draftTicket != packages.draftTicket { siteDraft = SiteDraft() }
            if next.job != nil {
                installOutput.read(model, source: .install, stream: next.stream, version: next.version)
            } else { installOutput = JobOutput() }
            packages = next
        }
        if moved || old.renewalVersion != snapshot.renewalVersion {
            renewals = model.renewalState()
            if section == .certs, renewals.job != nil {
                renewalOutput.read(model, source: .renew, stream: renewals.stream, version: renewals.version)
            }
        }
        if moved || old.orderVersion != snapshot.orderVersion { syncOrders() }
    }

    private func syncServices() -> Bool {
        let pane = model.serviceState()
        if pane.version != service.version || services.count != pane.count {
            var rows: [Service] = []
            while rows.count < pane.count {
                let block = model.serviceRows(offset: UInt32(rows.count), limit: 200)
                guard block.version == pane.version, !block.rows.isEmpty else { return false }
                rows += block.rows
            }
            services = rows
        }
        service = pane
        return true
    }

    private func readOutput(_ source: OutputSource, from: UInt64, to: UInt64, version: UInt64) -> Data? {
        var data = Data()
        var offset = from
        while offset < to {
            let block = model.textBlock(source: source, offset: offset, limit: UInt32(min(256 << 10, to - offset)))
            guard block.version == version, block.next > offset else { return nil }
            data.append(block.bytes)
            offset = block.next
        }
        return data
    }

    private func syncLogs() -> Bool {
        let next = model.logState()
        let reset = logs.journalRevision != next.journalRevision
        let dropped = reset ? journal.count : min(journal.count, Int(next.journalFirst) - Int(logs.journalFirst))
        let kept = journal.count - dropped
        var entries: [JournalEntry] = []
        while kept + entries.count < next.journalCount {
            let block = model.journalRows(offset: UInt32(kept + entries.count), limit: 200)
            guard block.version == next.version, !block.entries.isEmpty else { return false }
            entries += block.entries
        }
        var lines = matches
        if logs.matchesVersion != next.matchesVersion {
            lines = nil
            if let count = next.matchCount {
                var result: [String] = []
                while result.count < count {
                    let block = model.matchRows(offset: UInt32(result.count), limit: 200)
                    guard block.version == next.version, !block.lines.isEmpty else { return false }
                    result += block.lines
                }
                lines = result
            }
        }
        let replace = logs.fileRevision != next.fileRevision
        let skip = replace ? bytes.count : min(bytes.count, Int(max(next.first, logs.first) - logs.first))
        let start = replace ? next.first : max(next.first, logs.first)
        guard let prefix = readOutput(.file, from: next.first, to: start, version: next.version),
              let delta = readOutput(.file, from: start + UInt64(bytes.count - skip), to: next.first + next.loadedBytes, version: next.version) else { return false }
        if logs.filesVersion != next.filesVersion { files = model.logFiles() }
        if logs.matchesVersion != next.matchesVersion { matches = lines }
        if dropped > 0 { journal.removeFirst(dropped) }
        if !entries.isEmpty { journal.append(contentsOf: entries) }
        if skip > 0 { bytes.removeFirst(skip) }
        if !prefix.isEmpty { bytes.insert(contentsOf: prefix, at: bytes.startIndex) }
        if !delta.isEmpty { bytes.append(delta) }
        logs = next
        return true
    }

    public func showSiteLog() {
        model.showSiteLog()
        updateSnapshot()
    }

    public func showServiceLogs(_ service: Service) {
        model.showServiceLogs(service: service)
        updateSnapshot()
    }

    public func showNginx() {
        model.showNginx()
        updateSnapshot()
    }

    public func refresh(periodic: Bool = false) async {
        let work = model.refresh(periodic: periodic)
        await wait(periodic ? work : started(work))
        if !periodic, stats.visible, !Task.isCancelled { await showStats(for: stats.row, range: stats.range) }
    }

    public var readOnlyServices: Bool { snapshot.system == .windows }

    public func refused(_ action: ManageAction) -> Bool {
        _ = snapshot
        return model.refusal(action: action) != nil
    }

    func started(_ work: ManageWork) -> ManageWork {
        localIssue = nil
        updateSnapshot()
        return work
    }

    public var firewallBusy: Bool { refused(.firewall) || verifying != nil }

    public func refused(_ action: HostForwardAction) -> Bool {
        if case .delete = action { firewallBusy } else { false }
    }

    public func refused(_ row: Service, _ action: ServiceAction) -> Bool {
        refused(.service(scope: row.scope, unit: row.unit, action: action))
    }

    public func refused(_ job: Job) -> Bool {
        switch job {
        case .cron(let source, _): refused(.cron(source: source))
        case .timer(let scope, let timer): refused(.timer(scope: scope, unit: timer.unit))
        }
    }

    public func wait(_ work: ManageWork) async {
        await work.wait()
        updateSnapshot()
    }

    static func row<T>(_ rows: [T]?, _ index: UInt32?) -> T? {
        guard let rows, let index, rows.indices.contains(Int(index)) else { return nil }
        return rows[Int(index)]
    }

    @discardableResult public func select(_ service: Service) -> ManageWork {
        started(model.selectService(service: service))
    }

    @discardableResult public func request(_ service: Service, _ action: ServiceAction) -> ManageWork {
        started(model.requestService(service: service, action: action))
    }

    public func answer(_ request: Confirmation, _ yes: Bool) {
        _ = started(model.answerService(ticket: request.ticket, yes: yes))
    }

    @discardableResult public func edit(_ source: CronSource, entry: CronEntry? = nil, change: CronEdit? = nil) -> ManageWork {
        started(model.editCron(source: source, entry: entry, change: change))
    }

    public func preview(_ expression: String, editor: Editor) async throws -> [UInt64] {
        do {
            let result = try await model.previewCron(ticket: editor.ticket, expression: expression)
            try Task.checkCancellation()
            return result
        } catch {
            guard self.editor?.ticket == editor.ticket else { throw CancellationError() }
            throw error
        }
    }

    public func close(_ editor: Editor) {
        model.closeEditor(ticket: editor.ticket)
        updateSnapshot()
    }

    public func close(_ history: History) {
        model.closeHistory(ticket: history.ticket)
        updateSnapshot()
    }

    @discardableResult public func save(_ editor: Editor, _ change: CronEdit) -> ManageWork {
        started(model.saveCron(ticket: editor.ticket, change: change))
    }

    public func lastBackup(_ source: CronSource) async -> UInt64? { await model.lastBackup(source: source) }

    @discardableResult public func history(_ source: CronSource) -> ManageWork {
        started(model.openHistory(source: source))
    }

    public func rollback(_ history: History, _ backup: CronBackup) {
        _ = started(model.rollbackCron(ticket: history.ticket, backup: backup))
    }

    public func timer(_ scope: ManageScope, _ timer: RokanCore.Timer, _ action: TimerAction) {
        _ = started(model.runTimer(scope: scope, timer: timer, action: action))
    }

    @discardableResult public func query(older: Bool = false) -> ManageWork {
        started(model.queryJournal(older: older))
    }

    @discardableResult public func readFile(_ name: String, older: Bool = false) -> ManageWork {
        started(model.readFile(name: name, older: older))
    }

    public func invalidateSearch() { model.invalidateSearch(); updateSnapshot() }

    public func searchFile(_ keyword: String) async {
        await wait(started(model.searchFile(keyword: keyword)))
    }

    public func follow(_ value: Bool) {
        model.setFollowing(on: value)
        updateSnapshot()
    }
}

extension ServiceAction {
    @MainActor private static var language = ""
    @MainActor private static var titles: [ServiceAction: String] = [:]

    @MainActor public var title: String {
        if Self.language != Labels.shared.language {
            Self.language = Labels.shared.language
            Self.titles.removeAll(keepingCapacity: true)
        }
        if let value = Self.titles[self] { return value }
        let value = serviceActionTitle(action: self)
        Self.titles[self] = value
        return value
    }
}

extension FirewallEntry {
    public var editableRule: Rule? {
        if case .rule(let rule, _, _, _) = self { rule } else { nil }
    }
}

extension FirewallQuestion: Identifiable { public var id: UInt64 { ticket } }
extension PackagePrompt: Identifiable { public var id: UInt64 { ticket } }
extension RuleDraft: Identifiable { public var id: Self { self } }
extension SecuritySheet: Identifiable { public var id: Self { self } }

extension ManageStore {
    public func count(for section: Section) -> String? {
        snapshot.counts.first { $0.section == section }?.count.map(String.init)
    }

    public func describe(_ change: GuardedChange) -> String { describeChange(change: change) }
    public var canEditFirewall: Bool { !refused(.firewall) && firewall?.canEditRules == true }
    public func deleteRule(_ entry: FirewallEntry) { model.requestRuleDelete(entry: entry); updateSnapshot() }
    public func toggleFirewall() { model.toggleFirewall(); updateSnapshot() }
    public func dismissFirewallNotice() { model.dismissFirewallNotice(); updateSnapshot() }
    public func dismissSSHNotice() { model.dismissSshNotice(); updateSnapshot() }

    @discardableResult public func answerFirewall(_ question: FirewallQuestion, accept: Bool, allowSsh: Bool = true) -> ManageWork {
        started(model.answerFirewall(ticket: question.ticket, accept: accept, allowSsh: allowSsh))
    }

    public func submitRule(_ draft: RuleDraft) {
        ruleEditor = nil
        _ = started(model.submitRule(draft: draft))
    }

    public func retryRevert() { _ = started(model.retryRevert()) }

    public struct JobOutput {
        public private(set) var stream: UInt64 = 0
        public private(set) var first: UInt64 = 0
        public private(set) var bytes = Data()
        public private(set) var truncated = false
        private var held = Data()
        public var text: String { String(decoding: bytes, as: UTF8.self) }
        private var end: UInt64 { first + UInt64(bytes.count + held.count) }

        public init() {}

        mutating func read(_ model: ManageModel, source: OutputSource, stream: UInt64, version: UInt64) {
            let block = model.textBlock(source: source, offset: self.stream == stream ? end : 0, limit: 65536)
            guard block.version == version else { return }
            append(block, stream: stream)
        }

        mutating func append(_ block: OutputBlock, stream: UInt64) {
            if self.stream != stream || block.first >= end || (block.next == 0 && block.bytes.isEmpty) { bytes = Data() }
            else {
                bytes.append(held)
                if block.first > first { bytes.removeSubrange(..<Int(block.first - first)) }
            }
            self.stream = stream
            first = block.first
            bytes.append(block.bytes)
            held = bytes.suffix(Self.incomplete(bytes))
            bytes.removeLast(held.count)
            truncated = block.truncated
        }

        private static func incomplete(_ bytes: Data) -> Int {
            for (index, byte) in bytes.suffix(3).reversed().enumerated() where byte & 0xC0 != 0x80 {
                let length = byte < 0xC0 ? 1 : byte < 0xE0 ? 2 : byte < 0xF0 ? 3 : 4
                return index + 1 < length ? index + 1 : 0
            }
            return 0
        }
    }

    public func certSites(_ cert: CertItem) -> [CertSite] {
        _ = snapshot.sitesVersion
        return model.certSites(cert: cert)
    }

    public func filterCerts(attention: Bool, query: String) {
        model.filterCerts(attention: attention, query: query)
        updateSnapshot()
    }

    public func select(_ cert: CertItem) {
        model.selectCert(cert: cert)
        updateSnapshot()
    }

    public func showSite(_ target: SiteTarget) {
        model.showSite(target: target)
        updateSnapshot()
    }

    public func showSiteCert() {
        model.showSiteCert()
        updateSnapshot()
    }

    public var canRenew: Bool {
        _ = snapshot
        guard let name = selectedCert?.certbot?.name else { return false }
        return model.canRenew(name: name)
    }

    @discardableResult public func renew(_ mode: RenewMode) -> ManageWork? {
        guard let name = selectedCert?.certbot?.name else { return nil }
        forceCert = nil
        return started(model.renew(name: name, mode: mode))
    }

    public func forceRenewalText(_ name: String, days: Int64) -> ConfirmText {
        model.forceRenewalText(name: name, days: days)
    }

    #if canImport(RokanMock)
    func sampleRenewal(_ chunk: RenewChunk, days: Int64?) {
        model.sampleRenewal(chunk: chunk, days: days)
        updateSnapshot()
    }
    #endif
}

extension ManageStore {
    public var installNeed: EpelNeed? { pane.installNeed }
    public var banUnavailable: String? { pane.banUnavailable }
    public var originUnavailable: String? { sites?.realip == true ? nil : L("manage-origin-unsupported") }
    public var securityRules: [JailInfo] { pane.rules }
    public var migration: PortMigration? { pane.migration }
    public var securityConfirmation: ConfirmText? { model.securityConfirmation() }
    public func ruleName(_ name: String, manual: String) -> String { pane.manualRules.contains(name) ? manual : name }
    public func showLogins() { _ = started(model.showLogins()) }
    public func ban(_ address: String, hours: UInt8) { _ = started(model.banAddress(address: address, hours: hours)) }
    public func unban(_ address: String) { _ = started(model.unbanAddress(address: address)) }
    public func jail(_ rule: JailInfo, settings: SiteBan, enabled: Bool) {
        _ = started(model.editJail(rule: rule, settings: settings, enabled: enabled))
    }
    public func checkAddress(_ address: String, ban: Bool) -> AddressCheck { model.checkAddress(address: address, ban: ban) }
    public func removeAllow(_ address: String) { _ = started(model.removeAllow(address: address)) }
    public func addAllow(_ address: String) { _ = started(model.addAllow(address: address)) }
    public func closeOld(removeRule: Bool) -> SshChange? { model.closeOld(removeRule: removeRule) }
    public func applySSH(_ change: SshChange) { _ = started(model.applySsh(change: change)) }
    public func requestFirewall(_ change: FirewallChange) { model.requestFirewall(change: change); updateSnapshot() }
    public func showForwards(_ on: Bool) { model.showForwards(on: on); updateSnapshot() }
    public func selectForward(_ key: HostForwardKey?) { model.selectForward(key: key); updateSnapshot() }
    public func showFirewallService(_ name: String) { model.showFirewallService(name: name); updateSnapshot() }
    public func installSecurity(epel: Bool) {
        securitySheet = nil
        requestPackage(.fail2ban(epel: epel), action: .install)
    }

    #if canImport(RokanMock)
    public func sampleSecurity(_ edit: (inout SecurityPane) -> Void) {
        var sample = pane
        edit(&sample)
        model.sampleSecurity(state: sample.state, link: sample.link, bans: sample.bans)
        updateSnapshot()
    }
    public func markAddedSelf(_ address: String) { model.sampleAddedSelf(address: address); updateSnapshot() }
    public func sampleSSH(_ outcome: SshOutcome, change: SshChange) { model.sampleSsh(outcome: outcome, change: change); updateSnapshot() }
    public func sampleNotice(_ notice: FirewallNotice) { model.sampleNotice(notice: notice); updateSnapshot() }
    public func sampleFirewall(_ view: FirewallView) { model.sampleFirewall(view: view); updateSnapshot() }
    #endif
}
