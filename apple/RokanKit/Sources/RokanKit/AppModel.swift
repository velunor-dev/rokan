// Bridge can coalesce a lock and unlock. Revoke window state on every observed generation change
// before delivering shell callbacks. Register SessionsStore before FilesStore for shared focus changes.
// User navigation can animate an already mounted shell. Initial placement and session restoration are silent.
// shortcut: the independent pin panel monitor reads the full snapshot even when idle, revisit after profiling dozens of hosts.
import Foundation
import Observation
import RokanCore

@MainActor @Observable public final class AppModel {
    private var currentPage: AppPage
    @ObservationIgnored package private(set) var pageWasSelected = false
    public var page: AppPage {
        get { currentPage }
        set {
            app.navigate(page: newValue)
            updatePage(newValue, selected: false)
        }
    }

    public func navigate(to page: AppPage) {
        app.navigate(page: page)
        updatePage(page, selected: true)
    }

    public func openPlugins(for host: String) {
        app.openPlugins(host: host)
        updatePage(.plugins, selected: true)
    }

    private func updatePage(_ page: AppPage, selected: Bool) {
        guard page != currentPage else { return }
        pageWasSelected = selected
        currentPage = page
    }

    public private(set) var restores: UInt64
    public private(set) var boot: BootState
    public private(set) var screen: BootScreen
    public private(set) var pending: BootAction?
    public private(set) var failure: BootFailure?
    public private(set) var lock: LockView
    public private(set) var lockGeneration: UInt64
    public private(set) var restorePending: Bool
    public func noticeRoute(_ id: String) -> NoticeRoute { app.noticeRoute(id: id) }
    public var certAlerts: [CertAlert] { app.certAlerts() }
    public var pins: Pins { app.pins() }
    public let logDirectory = logDir()
    public var verboseLogging = logVerbose() {
        didSet { logSetVerbose(on: verboseLogging) }
    }
    public let settings: SettingsStore
    public let cloud: CloudStore
    public let restore: RestoreFlow
    let app: RokanCore.App
    public let ai: AiStore
    public let bench: BenchStore
    public let route: RouteStore
    public let latency: LatencyStore
    public let tunnels: TunnelStore
    public let windowsSetup: WindowsSetupStore
    public let desktops: DesktopsStore
    public let manage: ManageStore
    public let batches: Batches
    public private(set) var batchRuns: [BatchRun] = []

    public func components() async -> Result<String?, StoreError> {
        await withTaskCancellationHandler {
            do { return .success(try await app.components()) } catch { return .failure(StoreError(error)) }
        } onCancel: { [app] in
            app.cancelComponents()
        }
    }

    public func hostPlugin(_ host: String, _ id: String) -> ManageJump? {
        app.openHostPlugin(host: host, id: id)
    }

    public func refreshBatches() {
        let runs = batches.runs()
        if runs != batchRuns { batchRuns = runs }
    }

    @ObservationIgnored private var readyActions: [@MainActor () -> Void] = []
    @ObservationIgnored private var unlockActions: [@MainActor () -> Void] = []
    @ObservationIgnored private var lockActions: [@MainActor () -> Void] = []

    public init(app: RokanCore.App, bridge: Bridge) {
        self.app = app
        bench = BenchStore(app.bench(), bridge: bridge)
        route = RouteStore(app.route(), bridge: bridge)
        latency = LatencyStore(app.latency(), bridge: bridge)
        tunnels = TunnelStore(app.tunnels(), bridge: bridge)
        windowsSetup = WindowsSetupStore(app.windowsSetup(), bridge: bridge)
        desktops = DesktopsStore(app.desktops(), bridge: bridge)
        manage = ManageStore(app.manage(), installer: app.plugins(), bridge: bridge)
        ai = AiStore(app: app, bridge: bridge)
        batches = app.batches()
        let state = app.state()
        boot = state.boot
        currentPage = state.page
        screen = state.screen
        pending = state.pending
        failure = state.failure
        restores = state.restores
        lockGeneration = state.lockGeneration
        lock = state.lock
        restorePending = state.restorePending
        settings = SettingsStore(model: app.settings(), bridge: bridge)
        restore = RestoreFlow(app: app, bridge: bridge)
        cloud = CloudStore(model: app.cloud(), bridge: bridge)
        onLock { [manage] in manage.clearWindow() }
        onLock { [cloud] in cloud.clear() }
        onLock { [ai] in ai.lock() }
        bridge.on(.batch) { [weak self] in self?.refreshBatches() }
        bridge.on(.app) { [weak self] in
            guard let self else { return }
            apply(self.app.state())
        }
        if screen == .shell { app.enterShell() }
    }

    public func start(system: SystemInfo) {
        app.start(system: system)
        Labels.shared.sync()
    }

    public func onReady(_ action: @escaping @MainActor () -> Void) {
        if screen == .shell { action() } else { readyActions.append(action) }
    }

    public func onUnlock(_ action: @escaping @MainActor () -> Void) {
        unlockActions.append(action)
        if screen == .shell { action() }
    }

    public func onLock(_ action: @escaping @MainActor () -> Void) {
        lockActions.append(action)
    }

    public var lockedNow: Bool {
        app.state().lock.locked
    }

    var unlockedGeneration: UInt64? {
        let state = app.state()
        return state.lock.locked ? nil : state.lockGeneration
    }

    public func syncLock() {
        let state = app.state()
        if state.lockGeneration != lockGeneration { apply(state) }
    }

    public func lockApp() async {
        await app.lock()
    }

    public func unlock(password: String) async {
        await app.unlock(password: password)
    }

    public func resetPassword(words: String, newPassword: String) async {
        await app.resetPassword(words: words, newPassword: newPassword)
    }

    public func setPassword(current: String?, newPassword: String) async throws {
        try await app.setPassword(current: current, newPassword: newPassword)
    }

    public func removePassword(current: String) async throws {
        try await app.removePassword(current: current)
    }

    public func recoveryWords(password: String?) async throws -> RecoveryKey {
        try await app.recoveryWords(password: password)
    }

    public func exportBackup(path: String, password: String?) async throws {
        try await app.exportBackup(path: path, password: password)
    }

    public func exportLog(path: String, redact: Bool) async throws {
        try await Task.detached(priority: .userInitiated) { [app] in
            try app.exportLog(out: path, redact: redact)
        }.value
    }

    public func shutdown() {
        restore.close()
        cloud.clear()
        app.shutdown()
    }

    public nonisolated static let systemLanguage = Locale.preferredLanguages.first ?? "en"

    public static func systemInfo() -> SystemInfo {
        SystemInfo(locale: systemLanguage, preferredScale: 100)
    }

    private func begin(_ action: BootAction) -> Bool {
        guard app.beginBoot(action: action) else { return false }
        apply(app.state())
        return true
    }

    public func retry() {
        guard begin(.retry) else { return }
        Task { try? await app.retry() }
    }

    public func requestReset(confirm: @escaping @MainActor (String) async -> Bool) {
        guard let message = app.beginReset() else { return }
        apply(app.state())
        Task {
            if await confirm(message) {
                try? await app.confirmReset(password: nil)
            } else {
                app.cancelReset()
            }
        }
    }

    public func recover(words: String, password: String?) {
        guard begin(.recover) else { return }
        Task { try? await app.recover(words: words, password: password) }
    }

    public func finishWelcome() {
        guard begin(.finishWelcome) else { return }
        Task { try? await app.finishWelcome() }
    }

    func refresh() {
        apply(app.state())
    }

    private func apply(_ state: AppSnapshot) {
        let changedLock = state.lockGeneration != lockGeneration
        let entered = state.screen == .shell && (screen != .shell || changedLock)
        if state.boot != boot { boot = state.boot }
        if state.lock != lock { lock = state.lock }
        if state.restorePending != restorePending { restorePending = state.restorePending }
        updatePage(state.page, selected: !entered && state.restores == restores)
        if state.screen != screen { screen = state.screen }
        if state.pending != pending { pending = state.pending }
        if state.failure != failure { failure = state.failure }
        if state.restores != restores { restores = state.restores }
        if changedLock {
            lockGeneration = state.lockGeneration
            restore.close()
            for action in lockActions { action() }
        }
        guard entered else { return }
        app.enterShell()
        let ready = readyActions
        readyActions = []
        for action in ready + unlockActions { action() }
    }
}

@MainActor public struct Stores {
    public let pins: PinsStore
    public let tray: TrayStore
    public let activity: ActivityStore
    public let sessions: SessionsStore
    public let files: FilesStore
    public let hosts: HostsStore
    public let editor: EditorStore
    public let importer: ImportStore
    public let keys: KeysStore
    public let prompts: PromptsStore
    public let forwards: ForwardsStore
    public let commands: CommandsStore
    public let transfers: TransfersStore
    public let monitor: MonitorStore
    public let pinnedMonitor: MonitorStore
    public let ai: AiStore
    public let manage: ManageStore
    public let containers: ContainersStore
    public let processes: ProcessesStore
    public let documents: DocumentsStore
    public let costs: CostsStore
    public let plugins: PluginsStore

    public init(
        app: RokanCore.App, model: AppModel, bridge: Bridge, importer: (any ImportProtocol)? = nil,
        monitor: (any MonitorProtocol)? = nil
    ) {
        pins = PinsStore(pins: app.pins(), background: app.background(), bridge: bridge)
        tray = TrayStore(tray: app.tray(), bridge: bridge)
        activity = ActivityStore(log: app.activity(), bridge: bridge, app: model)
        sessions = SessionsStore(sessions: app.sessions(), bridge: bridge)
        files = FilesStore(files: app.files(), bridge: bridge)
        hosts = HostsStore(hosts: app.hosts(), sessions: sessions, bridge: bridge, app: model)
        editor = EditorStore(editor: app.editor(), bridge: bridge)
        self.importer = ImportStore(importer: importer ?? app.import(), bridge: bridge)
        keys = KeysStore(keys: app.keys(), bridge: bridge)
        prompts = PromptsStore(prompts: app.prompts(), bridge: bridge)
        forwards = ForwardsStore(forwards: app.forwards(), bridge: bridge)
        commands = CommandsStore(commands: app.commands(), bridge: bridge)
        transfers = TransfersStore(transfers: app.transfers(), bridge: bridge)
        let source = monitor ?? app.monitor()
        let summary = source.summary()
        self.monitor = MonitorStore(monitor: source, bridge: bridge, initial: summary)
        pinnedMonitor = MonitorStore(monitor: source, bridge: bridge, slot: .pin, initial: summary)
        ai = model.ai
        manage = model.manage
        containers = ContainersStore(containers: app.containers(), bridge: bridge)
        model.onLock { [containers] in containers.clearWindow() }
        processes = ProcessesStore(processes: app.processes(), bridge: bridge)
        documents = DocumentsStore(documents: app.documents(), bridge: bridge)
        costs = CostsStore(costs: app.costs(), bridge: bridge)
        plugins = PluginsStore(plugins: app.plugins(), bridge: bridge)
    }
}
