// Assembles the app and coordinates the main window, locks and termination. Retain Bridge because Rust's
// listener holds it weakly. Hosted tests bypass normal startup and supply their own model and services.
// Each launch installs its own diagnostics before constructing App. Hosted tests skip installation.
// Only host launches persist geometry and start system notices. Mock launches use a private wake center.
// Isolated launches use real workspace events. Route remote clipboard requests through ClipboardGate in both.
// Zoom shortcuts tolerate write failures because Rust keeps the change in memory for the next settings write.
// Capture the current page before dispatching a dock shortcut. Navigation can overtake the task.
// Recheck Rust's prompt queue before revealing the window because Stop or lock can precede bridge delivery.
// On lock, unwind menus and modal UI from the inside out before clearing input. Synchronize the lock and lay
// out the lock page before showing a hidden window or its terminal can remain in the accessibility tree.
// Set mainWindowHidden before orderOut. AppKit can still ask to terminate after the last window disappears.
// Cancel outstanding prompts before shutdown so no connection waits for an answer after the window closes.
// Isolated runs write "ISOLATED <Unix seconds to 3 decimals> pid=<pid> <event>" to stdout for monitoring scripts.
// After "started", entity changes reflect coalesced snapshots. Missing entities emit "removed" and fixtureTarget
// marks forwards to 127.0.0.1:22.
import AppKit
import Observation
import RokanCore
import RokanKit
import RokanTerminal
import RokanViews
import SwiftUI

@MainActor final class AppDelegate: NSObject, NSApplicationDelegate {
    var activate: @MainActor () -> Void = { NSApp.activate() }
    var makeKeyAndOrderFront: @MainActor (NSWindow) -> Void = { $0.makeKeyAndOrderFront(nil) }
    private var bridge: Bridge?
    private var model: AppModel?
    private var menuTarget: MenuTarget?
    private var systemEvents: SystemEvents?
    private var lockTriggers: LockTriggers?
    private var stores: Stores?
    @objc dynamic private(set) var mainWindowHidden = false
    private(set) var confirmer: (any Confirmer)?
    private var notifications: Notifications?
    private var watching: Watching?
    private var statusController: StatusController?
    private(set) var pinnedController: PinnedController?
    #if ROKAN_MOCK
    private var probe: Probe?
    private var isolatedLog = IsolatedLog()
    #endif
    private(set) var windowController: MainWindowController?
    private(set) var documentWindows: DocumentWindows?
    private(set) var promptPresenter: PromptPresenter?
    private(set) var conflictPresenter: PromptPresenter?
    private(set) var gate: QuitGate?
    private(set) var updates: Updates?

    static func pinHosts(for launch: Launch, make: @escaping () -> any StatusHost) -> (() -> any StatusHost)? {
        #if ROKAN_PERF
        if case .mock(.showcase, .pinnedIdle, nil) = launch { return make }
        #endif
        guard case .host = launch else { return nil }
        return make
    }

    func application(_ application: NSApplication, open urls: [URL]) {
        guard let model, !model.lockedNow else { return }
        let generation = model.lockGeneration
        for url in urls {
            model.cloud.finishLogin(url) { [weak self] in
                model.syncLock()
                if generation == model.lockGeneration && !model.lockedNow { self?.raise(page: nil) }
            }
        }
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let launch: Launch
        do {
            launch = try Launch.parse(CommandLine.arguments, environment: ProcessInfo.processInfo.environment)
        } catch {
            FileHandle.standardError.write(Data("\(error.message)\n".utf8))
            exit(2)
        }
        let bridge = Bridge()
        let app: RokanCore.App
        var status: (any StatusHost)?
        var saveFrame = false
        var samples: [Panel] = []
        var reduceMotion: (() -> Bool)?
        var workspace: NotificationCenter?
        switch launch {
        case .test:
            return
        case .host:
            if let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String {
                setClientVersion(platform: "macos", version: version)
            }
            let home = NSHomeDirectory()
            Log.host(home: home, development: Launch.development).install()
            status = StatusItem()
            let agents = Bundle.main.resourceURL?.appendingPathComponent("agent").path ?? ""
            app = RokanCore.App(development: Launch.development, home: home, agents: agents, listener: bridge.listener)
            saveFrame = true
            workspace = NSWorkspace.shared.notificationCenter
        #if ROKAN_MOCK
        case .mock(let scenario, let mode, _):
            Log.mock(String(describing: scenario)).install()
            app = RokanCore.App.mock(scenario: scenario, listener: bridge.listener)
            reduceMotion = { false }
            if case .shot = mode {
                ShotMotion.active = true
                reduceMotion = { true }
                break
            }
            samples = Samples.panels
        case .isolated(let root):
            let home = root.appendingPathComponent("home")
            do {
                try FileManager.default.createDirectory(at: home, withIntermediateDirectories: true)
            } catch {
                FileHandle.standardError.write(Data("-RokanIsolated cannot create \(home.path): \(error.localizedDescription)\n".utf8))
                exit(2)
            }
            Log.isolated(root).install()
            app = RokanCore.App.isolated(
                dataDir: root.appendingPathComponent("data").path, home: home.path, agents: "", listener: bridge.listener
            )
            workspace = NSWorkspace.shared.notificationCenter
        #endif
        }
        NSApp.appearance = NSAppearance(named: .darkAqua)
        let gate = ClipboardGate(
            sessions: app.sessions(), isAppActive: { NSApp.isActive },
            isWindowKey: { [weak self] in self?.windowController?.window?.isKeyWindow == true },
            write: { SystemPasteboard { _ in }.copy($0) }
        )
        bridge.onClipboard { gate.handle(session: $0, generation: $1, text: $2) }
        self.bridge = bridge
        let model = AppModel(app: app, bridge: bridge)
        model.start(system: AppModel.systemInfo())
        let stores = Stores(app: app, model: model, bridge: bridge)
        let sessions = stores.sessions
        present(model, stores: stores, saveFrame: saveFrame, reduceMotion: reduceMotion, samples: samples, status: status,
                pinHosts: Self.pinHosts(for: launch) { StatusItem() })
        observeLocal()
        app.transfers().watchEdits()
        let systemEvents = SystemEvents(center: workspace ?? NotificationCenter(), woke: sessions.sessions.systemWoke, backgroundWoke: app.background().systemWoke)
        systemEvents.observe(stores: stores, bridge: bridge)
        self.systemEvents = systemEvents
        if let workspace {
            lockTriggers = LockTriggers(
                model: model, workspace: workspace, distributed: DistributedNotificationCenter.default(),
                idleSeconds: { CGEventSource.secondsSinceLastEventType(.combinedSessionState, eventType: CGEventType(rawValue: ~0)!) }
            )
        }
        if case .host = launch { startNotices(app: app, model: model, stores: stores, bridge: bridge, controller: windowController!) }
        #if ROKAN_MOCK
        if case .isolated = launch {
            IsolatedLog.emit("started")
            let center = NotificationCenter.default
            center.addObserver(forName: NSApplication.didHideNotification, object: nil, queue: .main) { _ in IsolatedLog.emit("hidden") }
            center.addObserver(forName: NSApplication.didUnhideNotification, object: nil, queue: .main) { _ in IsolatedLog.emit("shown") }
            func observe(_ model: ModelId, _ changes: @escaping @MainActor () -> [String]) {
                let report: @MainActor () -> Void = { changes().forEach(IsolatedLog.emit) }
                report()
                bridge.on(model, report)
            }
            observe(.sessions) { [weak self] in self?.isolatedLog.changes(sessions: sessions.snapshot.sessions) ?? [] }
            observe(.pins) { [weak self] in self?.isolatedLog.changes(pins: stores.pins.snapshot.rows) ?? [] }
            observe(.forwards) { [weak self] in
                let rows = stores.forwards.snapshot.hosts.flatMap { stores.forwards.rows(for: $0.connection) }
                return self?.isolatedLog.changes(forwards: rows) ?? []
            }
            let monitor: @MainActor () -> [String] = { [weak self] in self?.isolatedLog.changes(monitor: stores.monitor.enabled) ?? [] }
            observe(.monitor, monitor)
            observe(.settings, monitor)
        }
        if case .mock(_, let mode, let prompt) = launch {
            if let sample = UserDefaults.standard.string(forKey: "RokanCloudSample") {
                model.onReady { [weak self] in
                    var snapshot = model.cloud.snapshot
                    snapshot.signedIn = "test@example.invalid"
                    snapshot.expired = sample == "expired"
                    model.cloud.preview(snapshot)
                    self?.windowController?.state.settingsCategory = .account
                    model.page = .settings
                    if sample == "preview" { model.restore.previewCloud(current: true) }
                }
            }
            if let prompt { model.onReady { app.mockPromptNext(prompt: prompt) } }
            if let mode {
                probe = Probe(mode: mode, model: model, delegate: self, app: app, stores: stores)
                probe?.start()
            }
        }
        #endif
    }

    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        terminate { sender.reply(toApplicationShouldTerminate: $0) }
    }

    func terminate(reply: @escaping @MainActor (Bool) -> Void) -> NSApplication.TerminateReply {
        guard let gate, let importer = stores?.importer else { return .terminateNow }
        var settle: (@MainActor () async -> Void)?
        if importer.busy { settle = { await importer.settled() } }
        switch gate.request(settle: settle, done: reply) {
        case .go: return .terminateNow
        case .wait, .ask: return .terminateLater
        case .refuse: return .terminateCancel
        }
    }

    func applicationWillTerminate(_ notification: Notification) {
        notifications?.clear()
        stores?.prompts.cancelAll()
        Log.info("ui.app", "terminating")
        model?.shutdown()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        !mainWindowHidden
    }

    private func canClose() -> Bool {
        guard let stores, let gate else { return true }
        guard !stores.importer.busy, !gate.pending else { return false }
        stores.tray.refresh()
        guard stores.tray.snapshot.busy else { return true }
        mainWindowHidden = true
        stores.prompts.cancelAll()
        promptPresenter?.update()
        conflictPresenter?.update()
        cleanUpWindow()
        windowController?.window?.orderOut(nil)
        Log.info("ui.window", "hidden")
        return false
    }

    func cleanUpWindow() {
        windowController?.state.sheet = nil
        windowController?.state.route = nil
        windowController?.state.toasts.clear()
        model?.route.update { $0.close() }
        model?.windowsSetup.update { $0.close() }
        stores?.editor.close()
        stores?.importer.close()
        stores?.forwards.cancelEdit()
        stores?.costs.update { $0.closeForm() }
    }

    func raise(page: AppPage?) {
        guard let controller = windowController, let window = controller.window else { return }
        model?.syncLock()
        if model?.lock.locked == true { window.contentView?.layoutSubtreeIfNeeded() }
        if mainWindowHidden { Log.info("ui.window", "reopened") }
        mainWindowHidden = false
        if let page {
            model?.navigate(to: page)
            if page == .terminal { controller.state.restoreCenter(.terminal) }
        }
        NSApp.unhide(nil)
        activate()
        if window.isMiniaturized { window.deminiaturize(nil) }
        makeKeyAndOrderFront(window)
        promptPresenter?.update()
        conflictPresenter?.update()
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        if let window = windowController?.window, mainWindowHidden || window.isMiniaturized || !window.isVisible {
            raise(page: nil)
        }
        return false
    }

    func present(
        _ model: AppModel, stores: Stores, saveFrame: Bool, reduceMotion: (() -> Bool)? = nil,
        pasteboard: NSPasteboard.Name = .general,
        picker: (any FilePicker)? = nil, saver: (any FileSaver)? = nil, paths: (any PathSaver)? = nil,
        revealer: any Revealer = WorkspaceRevealer(), editor: any EditorOpener = WorkspaceEditorOpener(),
        downloads: String = URL.downloadsDirectory.path, samples: [Panel] = [],
        quit: @escaping @MainActor () -> Void = { NSApp.terminate(nil) }, status: (any StatusHost)? = nil,
        pinHosts: (() -> any StatusHost)? = nil
    ) {
        let settings = model.settings
        let sessions = stores.sessions
        let pasteboard = SystemPasteboard(name: pasteboard) { [weak self] in self?.windowController?.state.toasts.copied($0) }
        let registry = ShortcutRegistry()
        registry.register(.zoomIn) { Task { @MainActor in try? await settings.zoomIn() } }
        registry.register(.zoomOut) { Task { @MainActor in try? await settings.zoomOut() } }
        registry.register(.zoomReset) { Task { @MainActor in try? await settings.zoomReset() } }
        registry.register(.terminalZoomIn) { Task { @MainActor in try? await settings.terminalZoomIn() } }
        registry.register(.terminalZoomOut) { Task { @MainActor in try? await settings.terminalZoomOut() } }
        registry.register(.terminalZoomReset) { Task { @MainActor in try? await settings.terminalZoomReset() } }
        for (action, forward) in [(ShortcutAction.previousPrompt, false), (.nextPrompt, true)] {
            registry.register(action) {
                guard model.page == .terminal, let view = NSApp.keyWindow?.firstResponder as? TerminalView else { return }
                view.jumpPrompt(forward: forward)
            }
        }
        let documentWindows = DocumentWindows(
            app: model, documents: stores.documents, savesFrame: saveFrame, order: { [weak self] in self?.makeKeyAndOrderFront($0) },
            unlock: { [weak self] in self?.raise(page: nil) }
        )
        self.documentWindows = documentWindows
        registry.register(.settings) { [weak self] in
            if documentWindows.inFront { self?.raise(page: .settings) } else { model.navigate(to: .settings) }
        }
        registry.register(.newConnection) { [weak self] in
            guard let state = self?.windowController?.state else { return }
            Task { await state.newConnection(app: model, editor: stores.editor) }
        }
        registry.register(.newLocalTerminal) {
            model.navigate(to: .terminal)
            sessions.openLocal()
        }
        let onTab = { (action: ShortcutAction, run: @escaping @MainActor (RokanCore.TabView) -> Void) in
            registry.register(action) {
                guard model.page == .terminal, let tab = sessions.activeTab else { return }
                run(tab)
            }
        }
        onTab(.closePane) { sessions.closeSession(session: $0.focused) }
        onTab(.closeTab) { sessions.closeTab(tab: $0.id) }
        onTab(.nextTab) { _ in sessions.nextTab() }
        onTab(.previousTab) { _ in sessions.previousTab() }
        onTab(.splitRight) { [weak self] tab in self?.windowController?.state.split(tab.focused, axis: .horizontal, in: tab, store: sessions) }
        onTab(.splitDown) { [weak self] tab in self?.windowController?.state.split(tab.focused, axis: .vertical, in: tab, store: sessions) }
        onTab(.expandPane) { [weak self] tab in self?.windowController?.state.toggleExpanded(tab.focused, in: tab, store: sessions) }
        for (action, axis, before) in [
            (ShortcutAction.movePaneLeft, RokanCore.Axis.horizontal, true), (.movePaneRight, .horizontal, false), (.movePaneUp, .vertical, true),
            (.movePaneDown, .vertical, false),
        ] {
            onTab(action) { [weak self] tab in self?.windowController?.state.movePane(tab.focused, axis: axis, before: before, in: tab, store: sessions) }
        }
        onTab(.movePaneToNewTab) { [weak self] tab in self?.windowController?.state.moveToNewTab(tab.focused, in: tab, store: sessions) }
        onTab(.focusNextPane) { sessions.focus(session: sessions.sessions.neighbour(session: $0.focused, forward: true)) }
        onTab(.focusPreviousPane) { sessions.focus(session: sessions.sessions.neighbour(session: $0.focused, forward: false)) }
        onTab(.find) { [weak self] _ in self?.windowController?.state.search.open() }
        onTab(.focusCommandBar) { [weak self] _ in
            guard let state = self?.windowController?.state else { return }
            if state.focusFilesPath(stores.files) { return }
            Task { await state.focusCommandBar(settings: settings) }
        }
        for (action, dock) in [(ShortcutAction.toggleSidebar, Dock.leading), (.toggleBottomPanel, .bottom), (.toggleRightPanel, .trailing)] {
            registry.register(action) { [weak self] in
                guard let state = self?.windowController?.state else { return }
                let page = model.page
                Task { await state.toggleDock(dock, page: page, settings: settings) }
            }
        }
        registry.register(.globalSearch) { [weak self] in self?.windowController?.state.focusSearch() }
        registry.register(.lock) { Task { await model.lockApp() } }
        self.model = model
        menuTarget = MenuTarget(registry: registry, model: model, documentInFront: { documentWindows.inFront })
        let window = { @MainActor @Sendable [weak self] in self?.windowController?.window }
        let dialogs = DialogConfirmer(settings: settings, window: window)
        let confirmer = UnlockedConfirmer(model: model, presenter: dialogs)
        self.confirmer = confirmer
        let gate = QuitGate(tray: stores.tray, confirmer: dialogs)
        let updates = Updates(bundle: .main, gate: gate)
        self.updates = updates
        buildMenu()
        let picker = picker ?? OpenPanelPicker(window: window)
        let saver = saver ?? SavePanelSaver(window: window)
        let paths = paths ?? SavePanelPathSaver(window: window)
        let root = Root(model: model, registry: registry, stores: stores, samples: samples, quit: quit) { message in
            await dialogs.confirm(
                Confirmation(
                    title: L("ui-reset-confirm-title"), message: message, action: L("ui-reset"), cancel: L("ui-cancel"),
                    identifier: "reset"
                )
            )
        }
        .environment(\.updates, updates)
        .services(
            confirmer: confirmer, picker: picker, saver: saver, paths: paths, pasteboard: pasteboard, revealer: revealer, editor: editor,
            downloads: downloads
        )
        .environment(\.documentPresenter, documentWindows)
        let windowController = MainWindowController(model: model, content: root, frameName: saveFrame ? "main" : nil)
        windowController.state.terminalReduceMotion = reduceMotion
        windowController.state.toasts.attach(to: windowController.window!, settings: settings)
        self.stores = stores
        self.gate = gate
        if let status {
            statusController = StatusController(host: status, model: model, stores: stores, actions: TrayActions(
                focus: sessions.focus(session:), raise: { [weak self] in self?.raise(page: $0) },
                lock: { Task { await model.lockApp() } }, quit: quit,
                startForward: { id in await stores.forwards.start(id) },
                stopForward: { id in
                    stores.forwards.switchForward(id, on: false) { await stores.forwards.stop(id) }
                }, busyQuitting: { gate.pending }
            ))
        }
        if let pinHosts {
            let pins = PinnedController(model: model, stores: stores, actions: PinnedActions(
                raise: { [weak self] in self?.raise(page: $0) }, focus: sessions.focus(session:), connect: sessions.connect(connection:),
                showFiles: { [state = windowController.state] in await state.showFiles(settings: model.settings) }
            ), makeHost: pinHosts)
            pins.beforeOpen = { [weak statusController] in statusController?.dismiss() }
            statusController?.beforeOpen = { [weak pins] in pins?.dismiss() }
            pinnedController = pins
        }
        self.windowController = windowController
        windowController.canClose = { [weak self] in self?.canClose() ?? true }
        windowController.onClose = { [weak self] in
            Log.info("ui.window", "closed")
            self?.cleanUpWindow()
            self?.windowController?.state.leaveBatch()
        }
        windowController.showWindow(nil)
        Log.info("ui.window", "opened")
        let state = windowController.state
        func wrap(_ view: some View) -> AnyView {
            AnyView(
                view
                    .environment(settings).environment(state).environment(model).environment(stores.sessions)
                    .environment(stores.hosts).environment(stores.editor).environment(stores.importer)
                    .environment(stores.keys).environment(stores.prompts).environment(stores.forwards)
                    .environment(stores.transfers).environment(stores.monitor).environment(stores.processes)
                    .environment(stores.activity).environment(stores.containers)
                    .services(
                        confirmer: confirmer, picker: picker, saver: saver, paths: paths, pasteboard: pasteboard, revealer: revealer,
                        editor: editor, downloads: downloads
                    )
            )
        }
        let prompts = stores.prompts
        let transfers = stores.transfers
        let hidden = { @MainActor [weak self] in self?.mainWindowHidden == true }
        func livePromptID() -> UInt64? {
            prompts.refresh()
            return model.lockedNow ? nil : prompts.snapshot.pending.first?.id
        }
        promptPresenter = PromptPresenter(
            window: windowController.window!, hidden: hidden,
            pending: { !model.lock.locked && !prompts.snapshot.pending.isEmpty },
            liveFront: livePromptID,
            reveal: { [weak self] in
                guard let self else { return }
                statusController?.dismiss()
                guard livePromptID() != nil else { return }
                raise(page: statusController?.trayStarts.isEmpty == false ? .forwards : nil)
            }, onClose: { prompts.cancelAll() }
        ) { wrap(RokanViews.PromptView(store: prompts, maxHeight: $0)) }
        conflictPresenter = PromptPresenter(
            window: windowController.window!, hidden: hidden,
            pending: { !model.lock.locked && transfers.pendingConflict != nil && !model.lockedNow }, onClose: {}
        ) { wrap(ConflictView(store: transfers, maxHeight: $0)) }
        let openMenus = OpenMenus()
        model.onLock { [weak self] in
            openMenus.cancelAll()
            ModalSheets.cancelAll()
            self?.promptPresenter?.update()
            self?.conflictPresenter?.update()
            self?.cleanUpWindow()
            state.forgetInput()
        }
        gate.hold = { [weak self] held in
            self?.promptPresenter?.held = held
            self?.conflictPresenter?.held = held
            if held {
                self?.raise(page: nil)
                self?.windowController?.window?.orderFrontRegardless()
            }
        }
    }

    func openNotice(_ id: String) {
        guard let model, let stores else { return }
        let sessions = stores.sessions
        switch model.noticeRoute(id) {
        case .raise:
            raise(page: nil)
        case .account:
            notifications?.withdraw([id])
            windowController?.state.settingsCategory = .account
            raise(page: .settings)
        case .session:
            sessions.focus(session: id)
            raise(page: .terminal)
        case .transfer:
            raise(page: .transfers)
        case .certificates(let connection):
            stores.manage.jump = (connection, .certs)
            raise(page: .manage)
        case .cost:
            windowController?.state.restoreCenter(.costs)
            raise(page: .costs)
        case .batch:
            notifications?.withdraw([id])
            raise(page: .transfers)
        case .monitor:
            MonitorNotice.open(id, model: model, sessions: sessions) { restoreTerminal in
                if restoreTerminal {
                    windowController?.state.restoreCenter(.terminal)
                    if id.hasPrefix("latency-") { windowController?.state.showMonitor(settings: model.settings) }
                }
                raise(page: nil)
            }
        }
    }

    private func updateLocal() {
        guard let model, let stores, let windowController else { return }
        let window = windowController.state
        stores.monitor.watchLocal(visible: localWatch(
            visible: window.visible, screen: model.screen, page: model.page,
            focusedLocal: stores.sessions.focusedSession?.target == .local, readings: window.showsLocalReadings
        ))
    }

    private func observeLocal() {
        withObservationTracking {
            updateLocal()
        } onChange: { [weak self] in
            Task { @MainActor in self?.observeLocal() }
        }
    }

    private func startNotices(app: RokanCore.App, model: AppModel, stores: Stores, bridge: Bridge, controller: MainWindowController) {
        let window = controller.window!
        let sessions = stores.sessions
        let system = UserNoticeCenter(locked: { model.lockedNow }) { [weak self] id in self?.openNotice(id) }
        let notifications = Notifications(center: system, app: app)
        model.onLock { notifications.lock() }
        model.onUnlock { notifications.unlock() }
        notifications.clear()
        bridge.on(.cloud) { notifications.updateCloud(defaults: .standard) }
        let poster = NoticePoster(app: app, post: notifications.post, withdraw: notifications.withdraw)
        poster.watch(bridge) {
            NSApp.isActive && controller.state.visible && !model.lockedNow && model.page == .transfers
        }
        let watching = Watching(
            sessions: sessions.sessions, model: model, window: controller.state, isAppActive: { NSApp.isActive },
            isWindowKey: { window.isKeyWindow }
        )
        let center = NotificationCenter.default
        for (name, object) in [
            (NSApplication.didBecomeActiveNotification, nil), (NSApplication.didResignActiveNotification, nil),
            (NSWindow.didBecomeKeyNotification, window), (NSWindow.didResignKeyNotification, window),
        ] as [(Notification.Name, NSWindow?)] {
            center.addObserver(forName: name, object: object, queue: .main) { _ in MainActor.assumeIsolated { watching.update() } }
        }
        watching.update()
        watching.observe()
        self.notifications = notifications
        self.watching = watching
    }

    private func buildMenu() {
        guard let menuTarget, let model, let updates else { return }
        withObservationTracking {
            NSApp.mainMenu = Menus.build(registry: menuTarget.registry, settings: model.settings, target: menuTarget, updates: updates)
        } onChange: { [weak self] in
            Task { @MainActor in self?.buildMenu() }
        }
    }
}

#if ROKAN_MOCK
struct IsolatedLog {
    private var sessions: [String: String] = [:]
    private var pins: [String: String] = [:]
    private var forwards: [String: String] = [:]
    private var monitor: Bool?

    static func line(_ event: String, at time: Date, pid: Int32) -> String {
        String(format: "ISOLATED %.3f pid=%d ", time.timeIntervalSince1970, pid) + event
    }

    static func emit(_ event: String) {
        FileHandle.standardOutput.write(Data("\(line(event, at: Date(), pid: getpid()))\n".utf8))
    }

    mutating func changes(sessions rows: [SessionView]) -> [String] {
        Self.changes(&sessions, rows.map { session in
            let connection = if case .ssh(let id, _) = session.target { id } else { "-" }
            let status = switch session.status {
            case .connecting: "connecting"
            case .connected: "connected"
            case .disconnected: "disconnected"
            case .reconnecting: "reconnecting"
            case .failed: "failed"
            case .exited: "exited"
            }
            return ("session \(session.id) \(connection)", status)
        })
    }

    mutating func changes(pins rows: [PinRow]) -> [String] {
        Self.changes(&pins, rows.map { ("pin \($0.connection)", "\($0.state)") })
    }

    mutating func changes(forwards rows: [ForwardRow]) -> [String] {
        Self.changes(&forwards, rows.map {
            let fixtureTarget = $0.targetHost == "127.0.0.1" && $0.targetPort == 22
            return ("forward \($0.id) \($0.connection)", "\($0.state) \($0.kind) \($0.listen) fixtureTarget=\(fixtureTarget ? 1 : 0)")
        })
    }

    mutating func changes(monitor enabled: Bool) -> [String] {
        defer { monitor = enabled }
        return monitor == enabled ? [] : ["monitor \(enabled ? "on" : "off")"]
    }

    private static func changes(_ previous: inout [String: String], _ rows: [(String, String)]) -> [String] {
        let current = Dictionary(uniqueKeysWithValues: rows)
        let changed = rows.compactMap { key, status in previous[key] == status ? nil : "\(key) \(status)" }
        let removed = previous.keys.filter { current[$0] == nil }.sorted()
        previous = current
        return changed + removed.map { "\($0) removed" }
    }
}
#endif

extension View {
    fileprivate func services(
        confirmer: any Confirmer, picker: any FilePicker, saver: any FileSaver, paths: any PathSaver, pasteboard: SystemPasteboard,
        revealer: any Revealer, editor: any EditorOpener, downloads: String
    ) -> some View {
        environment(\.confirmer, confirmer)
            .environment(\.filePicker, picker)
            .environment(\.fileSaver, saver)
            .environment(\.pathSaver, paths)
            .environment(\.pasteboard, pasteboard)
            .environment(\.clock, SystemClock())
            .environment(\.revealer, revealer)
            .environment(\.editorOpener, editor)
            .environment(\.downloads, downloads)
    }
}
