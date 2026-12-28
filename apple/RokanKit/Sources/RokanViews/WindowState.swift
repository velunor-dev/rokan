// Window-scoped state outlives page and dock content, including drafts, pending actions and cached terminals.
// Set terminalReduceMotion before the first cache access. Prepare a sheet's store before presenting it.
//
// Check lockGeneration before presenting a newly opened editor or queuing a recent path for the focused SSH session.
// Lock cleanup must close the notifications popover too. Leaving it open across a shell remount would mark new alerts
// read on unlock. Fill the command bar before awaiting focus so a later pick or edit wins.
//
// Apply dock edits inside SettingsStore.editLayout, settling the full page catalogue before selecting a panel so a
// first edit preserves tab order. Size-driven collapse and its overrides belong to this window only. Pane expansion
// belongs to the tab and follows focus within it. Restore the layout before splitting or moving a pane.
import AppKit
import Combine
import Foundation
import Observation
import RokanCore
import RokanKit

public enum Sheet: String, Identifiable, Sendable {
    case editor, importer, syncInput, windowsSetup

    public var id: Self { self }
}

@MainActor @Observable public final class WindowState {
    public var leadingInset: CGFloat = 0
    var bench: BenchRequest?
    public var route: RouteEntry?
    public var sheet: Sheet?
    @ObservationIgnored weak var activeEditor: EditorModel?
    @ObservationIgnored private var creating = false
    private(set) var editorRevision = 0
    var importSource: SourceKind?
    public var visible = true
    public var showsLocalReadings = false
    private(set) var motion = MotionPolicy.focused
    @ObservationIgnored private var motionObserver: AnyCancellable?

    public func watchMotion(of window: NSWindow) {
        motionObserver = MotionPolicy.observe(window) { [weak self] policy in
            self?.motion = policy
            self?.visible = policy != .hidden
        }
    }

    @ObservationIgnored public var expandedGroups: Set<String> = [] {
        didSet { sidebarTable?.sync(toggled: true) }
    }
    @ObservationIgnored var collapsedGroups: Set<String?> = [] {
        didSet { sidebarTable?.sync(toggled: true) }
    }
    @ObservationIgnored weak var sidebarTable: SidebarTable.Coordinator?
    public var liveDocks: [String: Set<Dock>] = [:]
    public var dockAuto: [String: Set<Dock>] = [:]
    var pendingDocks: [String: [Dock: (collapsed: Bool, token: UUID)]] = [:]
    var dockShown: [String: Set<Dock>] = [:]
    public var maximized: Set<String> = []
    public var expanded: Set<String> = []
    public var centerMin: [String: CGFloat] = [:]
    var notifications = false
    var transfersList = false
    var dockDrag: DockDrag?
    var size = CGSize.zero
    var settingsSidebar: Bool?
    var groupNaming = GroupNaming()
    var addingQuickCommand = false
    public var settingsCategory = SettingsPage.Category.general
    #if canImport(RokanMock)
    public internal(set) static var plotCommits = 0
    public internal(set) static var processCommits = 0
    public var previewBench = false
    public var previewQuickID: String?
    #endif
    var keysTab = KeysTab.keys
    let settingsRows = SettingsRows()
    let shortcutRecorder = ShortcutRecorder()
    public let search = TerminalSearch()
    public let commandBar = CommandBarModel()
    let batch = BatchState()
    public var editingWidgets = false
    let widgetStatus = PickStatus()
    public let hostSearch = HostSearch()
    public let hostTable = HostTableProbe()
    let overviewStatus = PickStatus()
    let forwardsStatus = PickStatus()
    let costsStatus = PickStatus()
    var searchesPlugins = false
    let forwardCopied = CopyMark()
    public let toasts = Toasts()
    let transfersStatus = PickStatus()
    let sidebarStatus = PickStatus()
    let layoutStatus = PickStatus()
    let files = FilesPanelModel()
    let filesStatus = PickStatus()
    let processesStatus = PickStatus()
    @ObservationIgnored var processesPending = false
    @ObservationIgnored public var terminalReduceMotion: (() -> Bool)?
    @ObservationIgnored private var terminalViews: TerminalViewCache?

    public init() {}

    public func openImporter(_ source: SourceKind? = nil) {
        importSource = source
        sheet = .importer
    }

    static func layoutPage(_ page: AppPage) -> String? {
        switch page {
        case .overview: "overview"
        case .terminal: "terminal"
        case .transfers: "transfers"
        case .containers: "containers"
        case .manage: "manage"
        case .forwards: "forwards"
        case .ai: "ai"
        case .costs: "costs"
        case .plugins: "plugins"
        case .settings: nil
        }
    }

    public func toggleExpanded(_ session: String, in tab: RokanCore.TabView, store: SessionsStore) {
        if expanded.contains(tab.id) {
            expanded.remove(tab.id)
        } else if store.expandPane(session: session) {
            expanded.insert(tab.id)
        }
    }

    func keepExpanded(_ tabs: [RokanCore.TabView]) {
        expanded = expanded.filter { id in tabs.contains { $0.id == id && $0.leaves.count > 1 } }
    }

    public func split(_ session: String, axis: Axis, before: Bool = false, in tab: RokanCore.TabView, store: SessionsStore) {
        expanded.remove(tab.id)
        store.split(session: session, axis: axis, before: before)
    }

    public func movePane(_ session: String, axis: Axis, before: Bool, in tab: RokanCore.TabView, store: SessionsStore) {
        expanded.remove(tab.id)
        store.movePane(session: session, axis: axis, before: before)
    }

    public func moveToNewTab(_ session: String, in tab: RokanCore.TabView, store: SessionsStore) {
        expanded.remove(tab.id)
        store.moveToNewTab(session: session)
    }

    public func openPermissions(at place: FilesPlace, revision: UInt64, rows: [(id: String, name: String)], modes: FileModes) {
        files.permissions(at: place, revision: revision, rows: rows, modes: modes)
    }

    public func restoreCenter(_ page: AppPage) {
        if let key = Self.layoutPage(page) { maximized.remove(key) }
    }

    public func showMonitor(settings: SettingsStore) {
        editingWidgets = false
        let layout = settings.layout(page: "terminal")
        prefer([Dock.leading, .bottom].first { layout?[$0].panels.contains("monitor") == true } ?? .trailing, page: "terminal")
    }

    func settingsSidebarFits(_ settings: SettingsStore) -> Bool {
        let metrics = settings.theme.metrics
        return !settings.snapshot.autoCollapse || size.width == 0 || size.width >= CGFloat(metrics.sidebarWidth + metrics.centerMinWidth)
    }

    func showsSettingsSidebar(_ settings: SettingsStore) -> Bool {
        settingsSidebar ?? settingsSidebarFits(settings)
    }

    func setSettingsSidebar(_ show: Bool, settings: SettingsStore) {
        settingsSidebar = show == settingsSidebarFits(settings) ? nil : show
    }

    public func toggleDock(_ dock: Dock, page: AppPage, settings: SettingsStore) async {
        if page == .settings && dock == .leading {
            setSettingsSidebar(!showsSettingsSidebar(settings), settings: settings)
            return
        }
        guard let key = Self.layoutPage(page), liveDocks[key]?.contains(dock) == true else { return }
        await toggle(dock, page: key, panels: [], settings: settings)
    }

    func prefer(_ dock: Dock, page key: String) {
        if dock != .bottom { dockShown[key]?.remove(dock == .leading ? .trailing : .leading) }
        dockShown[key, default: []].insert(dock)
    }

    func toggle(_ dock: Dock, page key: String, panels: [PanelSlot], settings: SettingsStore) async {
        if dock == .bottom { maximized.remove(key) }
        if dockAuto[key]?.contains(dock) == true {
            prefer(dock, page: key)
            return
        }
        if dockShown[key]?.remove(dock) != nil { return }
        await editLayout(page: key, panels: panels, settings: settings, .toggle(dock: dock))
        if dockAuto[key] != nil && settings.layout(page: key)?[dock].collapsed == false { prefer(dock, page: key) }
    }

    func editLayout(page key: String, panels: [PanelSlot], settings: SettingsStore, _ edit: LayoutEdit) async {
        let pick = layoutStatus.start()
        let result = await settings.editLayout(page: key, panels: panels, edit: edit)
        layoutStatus.finish(pick, error: result.message)
    }

    func resetLayouts(settings: SettingsStore) async throws {
        maximized = []
        try await settings.resetLayouts()
    }

    public func focusSearch() {
        hostSearch.focus()
    }

    public func recordShortcut(_ action: ShortcutAction, key: String, modifiers: [Modifier], settings: SettingsStore) {
        shortcutRecorder.record(action, key: key, modifiers: modifiers, settings: settings, rows: settingsRows)
    }

    public func forgetInput() {
        bench = nil
        route = nil
        batch.reset()
        shortcutRecorder.cancel()
        groupNaming = GroupNaming()
        if sheet == .syncInput { sheet = nil }
        commandBar.clear()
        search.dismiss()
        hostSearch.clear()
        dockDrag = nil
        notifications = false
        transfersList = false
        files.forgetReveal()
    }

    public func leaveBatch() {
        batch.reset()
    }

    public func newConnection(app: AppModel, editor: EditorStore) async {
        guard !creating, sheet == nil || sheet == .editor else { return }
        creating = true
        defer { creating = false }
        let lock = app.lockGeneration
        if sheet == .editor || editor.snapshot.open {
            guard let activeEditor, sheet == .editor else { return }
            await activeEditor.cancel()
            guard sheet == nil, !editor.snapshot.open, app.lockGeneration == lock else { return }
            editorRevision += 1
        }
        if hostSearch.isOpen {
            await hostSearch.create(window: self, editor: editor, app: app)
            return
        }
        let pick = sidebarStatus.start()
        let result = await editor.open(id: nil, group: nil)
        if case .success = result, app.lockGeneration == lock { sheet = .editor }
        sidebarStatus.finish(pick, error: result.message)
    }

    func open(host id: String, hosts: HostsStore, editor: EditorStore, app: AppModel) async -> String? {
        let lock = app.lockGeneration
        switch await hosts.open(id: id, editor: editor) {
        case .connected: return nil
        case .editing:
            if app.lockGeneration == lock { sheet = .editor }
            return nil
        case .failed(let message): return message
        }
    }

    func reveal(
        recent id: String, files: FilesStore, sessions: SessionsStore, hosts: HostsStore, editor: EditorStore, app: AppModel,
        settings: SettingsStore
    ) async -> String? {
        let lock = app.lockGeneration
        let connection: String
        switch await files.recentConnection(id) {
        case .success(let found): connection = found
        case .failure(let error): return error.message
        }
        if !hosts.focus(id: connection), let failure = await open(host: connection, hosts: hosts, editor: editor, app: app) {
            return failure
        }
        guard app.lockGeneration == lock, let session = sessions.focusedSession, case .ssh(connection, _) = session.target else {
            return nil
        }
        self.files.queue(FilesPanelModel.Reveal(session: session.id, id: id))
        await showFiles(settings: settings)
        return nil
    }

    public func focusFilesPath(_ store: FilesStore) -> Bool {
        guard files.pathVisible, FilesPanelModel.canGo(store.snapshot, session: store.session) else { return false }
        if files.pathDraft == nil { files.editPath(FilesToolbar.shown(store.snapshot.path, windows: store.snapshot.windows), store: store) }
        files.pathRequests += 1
        return true
    }

    public func focusCommandBar(settings: SettingsStore) async {
        restoreCenter(.terminal)
        commandBar.focus()
        if !layoutStatus.value(settings.snapshot.commandBar) { await setCommandBar(true, settings: settings).value }
    }

    func fillCommandBar(_ line: String, settings: SettingsStore) async {
        commandBar.fill(line)
        await focusCommandBar(settings: settings)
    }

    public func showFiles(settings: SettingsStore) async {
        await show("files", settings: settings)
    }

    func showContainerConsole(settings: SettingsStore) async {
        let panels = [PanelSlot(id: "container-hosts", dock: .leading), PanelSlot(id: "container-detail", dock: .trailing),
                      PanelSlot(id: "container-console", dock: .bottom)]
        await editLayout(page: "containers", panels: panels, settings: settings, .activate(panel: "container-console"))
    }

    func showCommandHistory(settings: SettingsStore) async {
        await show("command-history", settings: settings)
    }

    private func show(_ panel: String, settings: SettingsStore) async {
        await editLayout(page: "terminal", panels: Panels.terminal, settings: settings, .activate(panel: panel))
    }

    func setCommandBar(_ on: Bool, settings: SettingsStore) -> Task<Void, Never> {
        layoutStatus.run(pending: on) { try await settings.setCommandBar(on).get() }
    }

    func openQuickCommands(app: AppModel, adding: Bool = false) {
        addingQuickCommand = adding
        settingsCategory = .quickCommands
        app.navigate(to: .settings)
    }

    func focusTerminal(_ session: SessionView?) {
        guard let session, let view = terminalViews?.cached(session.id) else { return }
        view.window?.makeFirstResponder(view)
    }

    func terminals(store: SessionsStore, transfers: TransfersStore, model: AppModel, registry: ShortcutRegistry) -> TerminalViewCache {
        if let terminalViews { return terminalViews }
        let cache = TerminalViewCache(
            store: store, transfers: transfers, model: model, registry: registry, reduceMotion: terminalReduceMotion,
            copied: { [weak self] in self?.toasts.copied($0) }
        )
        terminalViews = cache
        return cache
    }
}
