// Observable Rust settings. Refresh after writes without waiting for notifications so callers see Rust's actual
// values, including clamping and changes retained in memory after a persistence failure.
//
// The core edits layouts too, so its notification renews every page that was asked for, also one without a layout yet.
//
// Rust serializes edits. Keep only the records read by this UI. Read host sort and grouping
// from HostsSnapshot because Hosts writes those independently.
import Observation
import RokanCore

@MainActor @Observable public final class SettingsStore: SnapshotStore<SettingsSnapshot> {
    public private(set) var theme: Theme
    public private(set) var shortcuts: [Shortcut]
    public private(set) var monitorLocal: Bool
    public private(set) var overviewMode: OverviewMode
    public private(set) var desktopCards: Bool
    public private(set) var monitorWidgets: [MonitorWidget]
    public private(set) var quickGroups: [QuickGroup]
    public private(set) var quickCommandsError: String?
    public private(set) var tables: [String: TableState] = [:]
    public private(set) var layouts: [String: PageLayout] = [:]
    @ObservationIgnored private var pages: Set<String> = []
    private let model: SettingsModel

    public init(model: SettingsModel, bridge: Bridge) {
        self.model = model
        let initial = model.state()
        theme = Theme(model.theme())
        shortcuts = model.shortcuts()
        monitorLocal = model.monitorLocal()
        overviewMode = model.overviewMode()
        desktopCards = model.desktopCards()
        monitorWidgets = model.monitorWidgets()
        quickGroups = model.quickGroups(query: "")
        quickCommandsError = model.quickCommandsError()
        super.init(bridge, .settings, initial: initial, read: model.state)
        bridge.on(.app) { [weak self] in self?.refreshCommands() }
    }

    override func updateSnapshot() {
        super.updateSnapshot()
        let theme = Theme(model.theme())
        if theme != self.theme { self.theme = theme }
        let shortcuts = model.shortcuts()
        if shortcuts != self.shortcuts { self.shortcuts = shortcuts }
        let local = model.monitorLocal()
        if local != monitorLocal { monitorLocal = local }
        let mode = model.overviewMode()
        if mode != overviewMode { overviewMode = mode }
        let cards = model.desktopCards()
        if cards != desktopCards { desktopCards = cards }
        let widgets = model.monitorWidgets()
        if widgets != monitorWidgets { monitorWidgets = widgets }
        refreshLayouts()
        refreshCommands()
    }

    private func refreshLayouts() {
        let next = Dictionary(uniqueKeysWithValues: pages.compactMap { page in model.layout(page: page).map { (page, $0) } })
        if next != layouts { layouts = next }
    }

    private func refreshCommands() {
        quickCommandsError = model.quickCommandsError()
        let groups = model.quickGroups(query: "")
        if groups != quickGroups { quickGroups = groups }
    }

    public func quickGroups(matching query: String) -> [QuickGroup] {
        query.isEmpty ? quickGroups : model.quickGroups(query: query)
    }

    public func setOverviewMode(_ mode: OverviewMode) {
        model.setOverviewMode(mode: mode)
        updateSnapshot()
    }

    public func setDesktopCards(_ on: Bool) {
        model.setDesktopCards(on: on)
        updateSnapshot()
    }

    public func setDesktopRefreshSeconds(_ seconds: UInt32) async throws {
        try await apply { try await model.setDesktopRefreshSeconds(seconds: seconds) }
    }

    public func setMonitorWidgets(_ widgets: [MonitorWidget]?) async throws {
        try await apply { try await model.setMonitorWidgets(widgets: widgets) }
    }

    public func saveQuickCommand(id: String?, name: String, command: String, group: String, click: QuickClick) async throws {
        try await apply { try await model.saveQuickCommand(id: id, name: name, command: command, group: group, click: click) }
    }

    public func deleteQuickCommand(id: String) async throws {
        try await apply { try await model.deleteQuickCommand(id: id) }
    }

    public func moveQuickCommand(id: String, target: String) async throws {
        try await apply { try await model.moveQuickCommand(id: id, target: target) }
    }

    public func shortcut(_ action: ShortcutAction) -> Shortcut? {
        _ = shortcuts
        return model.shortcut(action: action)
    }

    func listedShortcuts(registered: [ShortcutAction], globalOnly: Bool) -> [Shortcut] {
        _ = shortcuts
        return model.listedShortcuts(registered: registered, globalOnly: globalOnly)
    }

    public func checkShortcut(_ action: ShortcutAction, key: String, modifiers: [Modifier]) -> ShortcutCheck {
        model.checkShortcut(action: action, key: key, modifiers: modifiers)
    }

    public func checkShortcutReset(_ action: ShortcutAction) -> ShortcutCheck { model.checkShortcutReset(action: action) }

    public func setShortcut(_ action: ShortcutAction, key: String, modifiers: [Modifier]) async throws {
        try await apply { try await model.setShortcut(action: action, key: key, modifiers: modifiers) }
    }

    public func resetShortcuts() async throws { try await apply { try await model.resetShortcuts() } }

    public func table(_ table: String) -> TableState? {
        if let cached = tables[table] { return cached }
        let state = model.table(table: table)
        if let state { tables[table] = state }
        return state
    }

    public func layout(page: String) -> PageLayout? {
        if let cached = layouts[page] { return cached }
        pages.insert(page)
        let layout = model.layout(page: page)
        if let layout { layouts[page] = layout }
        return layout
    }

    @discardableResult public func setColumns(table: String, columns: [ColumnState]) async -> Result<Void, StoreError> {
        defer { refreshTable(table) }
        return await Self.write { try await model.setColumns(table: table, columns: columns).wait() }
    }

    @discardableResult public func editColumns(table: String, defs: [ColumnDef], edit: ColumnsEdit) async -> Result<Void, StoreError> {
        defer { refreshTable(table) }
        return await Self.write { try await model.editColumns(table: table, defs: defs, edit: edit).wait() }
    }

    private func refreshTable(_ table: String) {
        let next = model.table(table: table)
        if next != tables[table] { tables[table] = next }
    }

    @discardableResult public func editLayout(page: String, panels: [PanelSlot], edit: LayoutEdit) async -> Result<Void, StoreError> {
        let result = await Self.write { try await model.editLayout(page: page, panels: panels, edit: edit).wait() }
        pages.insert(page)
        refreshLayouts()
        return result
    }

    public func resetLayouts() async throws {
        defer { refreshLayouts() }
        try await Self.write { try await model.resetLayouts().wait() }.get()
    }

    public func setMonitorLocal(_ enabled: Bool) async throws {
        try await apply { try await model.setMonitorLocal(enabled: enabled) }
    }

    private func apply(_ action: () async throws -> Void) async throws {
        defer { updateSnapshot() }
        try await action()
    }

    private static func write(_ action: () async throws -> Void) async -> Result<Void, StoreError> {
        do {
            try await action()
            return .success(())
        } catch {
            return .failure(StoreError(message: error.message))
        }
    }

    public func setLanguage(_ choice: LanguageChoice) async throws {
        try await apply { try await model.setLanguage(language: choice) }
    }

    public func setUiScale(_ scale: UInt32) async throws {
        try await apply { try await model.setUiScale(scale: scale) }
    }

    public func zoomIn() async throws { try await apply { try await model.zoomIn() } }

    public func zoomOut() async throws { try await apply { try await model.zoomOut() } }

    public func zoomReset() async throws { try await apply { try await model.zoomReset() } }

    public func terminalZoomIn() async throws { try await apply { try await model.terminalZoomIn() } }

    public func terminalZoomOut() async throws { try await apply { try await model.terminalZoomOut() } }

    public func terminalZoomReset() async throws { try await apply { try await model.terminalZoomReset() } }

    public func setDensity(_ density: Density) async throws {
        try await apply { try await model.setDensity(density: density) }
    }

    public func setTheme(_ name: String) async throws { try await apply { try await model.setTheme(name: name) } }

    public func setUiFont(_ font: String) async throws { try await apply { try await model.setUiFont(font: font) } }

    public func setReduceMotion(_ motion: ReduceMotion) async throws {
        try await apply { try await model.setReduceMotion(motion: motion) }
    }

    public func setAutoCollapse(_ on: Bool) async throws { try await apply { try await model.setAutoCollapse(on: on) } }

    public func setTerminalFont(_ font: String) async throws {
        try await apply { try await model.setTerminalFont(font: font) }
    }

    public func setTerminalFontSize(_ size: UInt32) async throws {
        try await apply { try await model.setTerminalFontSize(size: size) }
    }

    public func setScrollback(_ lines: UInt32) async throws {
        try await apply { try await model.setScrollback(lines: lines) }
    }

    public func setOsc52Write(_ allowed: Bool) async throws {
        try await apply { try await model.setOsc52Write(allowed: allowed) }
    }

    public func setOptionAsMeta(_ on: Bool) async throws { try await apply { try await model.setOptionAsMeta(on: on) } }

    public func setCostReminder(_ days: UInt16?) async throws {
        try await apply { try await model.setCostReminder(days: days) }
    }

    public func setCostLookup(_ on: Bool) async throws {
        try await apply { try await model.setCostLookup(on: on) }
    }

    public func setCostCurrency(_ code: String?) async throws {
        try await apply { try await model.setCostCurrency(currency: code.map { .code(code: $0) } ?? CostCurrency.none) }
    }

    public func currencyChoices() -> [CurrencyChoice] {
        _ = (snapshot, Labels.shared.language)
        return model.currencyChoices()
    }

    public func setCertNotice(_ on: Bool) async throws {
        try await apply { try await model.setCertNotice(on: on) }
    }

    public func hideUpdate(_ version: String) async throws {
        try await apply { try await model.hideUpdate(version: version) }
    }

    public func setTransferNotice(_ on: Bool) async throws {
        try await apply { try await model.setTransferNotice(on: on) }
    }

    public func setAutoConnect(_ on: Bool) async throws {
        try await apply { try await model.setAutoConnect(on: on) }
    }

    public func setRestoreConnections(_ on: Bool) async throws {
        try await apply { try await model.setRestoreConnections(on: on) }
    }

    public func setLockIdleMinutes(_ minutes: UInt32) async throws {
        try await apply { try await model.setLockIdleMinutes(minutes: minutes) }
    }

    public func setLockOnSleep(_ on: Bool) async throws { try await apply { try await model.setLockOnSleep(on: on) } }

    public func setRecoverySaved(_ rootID: String) async throws {
        try await apply { try await model.setRecoverySaved(rootId: rootID) }
    }

    @discardableResult public func setCommandBar(_ on: Bool) async -> Result<Void, StoreError> {
        defer { updateSnapshot() }
        return await Self.write { try await model.setCommandBar(on: on) }
    }

    @discardableResult public func setEditorAdvanced(_ on: Bool) async -> Result<Void, StoreError> {
        defer { updateSnapshot() }
        return await Self.write { try await model.setEditorAdvanced(on: on) }
    }

    public func setFileOpener(_ opener: FileOpener) async throws {
        try await apply { try await model.setFileOpener(opener: opener) }
    }

    @discardableResult public func setEditorApp(_ path: String) async -> Result<Void, StoreError> {
        defer { updateSnapshot() }
        return await Self.write { try await model.setEditorApp(path: path) }
    }
}
