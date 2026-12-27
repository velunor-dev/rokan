// Tests settings controls, persistence and failures. Held saves let the tests exercise overlapping edits
// without depending on write latency.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing
import UniformTypeIdentifiers

@MainActor struct SettingsTests {
    @Test func themeItemsMarkInvalid() async throws {
        let fixture = try await Fixture.make(.userThemes)
        defer { fixture.model.shutdown() }
        let (items, selected) = AppearanceSection.themeItems(fixture.model.settings.snapshot)
        let broken = try #require(items.first { $0.name == "broken" })
        #expect(broken.enabled == false)
        #expect(broken.title.hasSuffix(L("ui-theme-invalid")))
        #expect(items.first { $0.name == "alt" }?.enabled == true)
        #expect(items.first { $0.name == "dark" }?.enabled == true)
        #expect(selected == "dark")
    }

    @Test func staleThemeSelectsBuiltin() async throws {
        let fixture = try await Fixture.make(.userThemes)
        defer { fixture.model.shutdown() }
        var snapshot = fixture.model.settings.snapshot
        snapshot.theme = "gone"
        #expect(AppearanceSection.themeItems(snapshot).selected == "dark")
    }

    @Test func themesErrorShown() async throws {
        let fixture = try await Fixture.make(.themesUnreadable)
        defer { fixture.model.shutdown() }
        let snapshot = fixture.model.settings.snapshot
        #expect(snapshot.themesError != nil)
        #expect(AppearanceSection.themeItems(snapshot).items.map(\.name) == ["dark"])
    }

    @Test func fontFamiliesIncludeCurrent() {
        let families = TerminalSection.fontFamilies(current: "No Such Mono")
        #expect(families.contains("No Such Mono"))
        #expect(Set(families).count == families.count)
    }

    @Test func categoryArrows() {
        let categories = SettingsPage.Category.allCases
        #expect(categories.neighbour(of: .general, moving: .down, vertical: true) == .appearance)
        #expect(categories.neighbour(of: .appearance, moving: .up, vertical: true) == .general)
        #expect(categories.neighbour(of: .general, moving: .up, vertical: true) == nil)
        #expect(categories.neighbour(of: .shortcuts, moving: .down, vertical: true) == .quickCommands)
        #expect(categories.neighbour(of: .quickCommands, moving: .down, vertical: true) == .backup)
        #expect(categories.neighbour(of: .backup, moving: .down, vertical: true) == .account)
        #expect(categories.neighbour(of: .account, moving: .down, vertical: true) == .about)
        #expect(categories.neighbour(of: .about, moving: .down, vertical: true) == nil)
        #expect(categories.neighbour(of: .general, moving: .right, vertical: true) == nil)
        #expect(categories.neighbour(of: .general, moving: .down) == nil)
    }

    @Test func stepperWritesOneAtATimeAndCoalesces() async throws {
        let store = Store(13)
        let model = StepperModel()
        let press = { (up: Bool) in
            model.press(up: up, saved: store.value, setting: .fontSize, save: store.save)
        }
        press(true)
        press(true)
        press(false)
        press(true)
        press(true)
        try await store.waitUntil(count: 1)
        #expect(store.writes == [14])
        #expect(model.pending == 16)
        store.end()
        try await store.waitUntil(count: 2)
        #expect(store.writes == [14, 16])
        press(true)
        store.end()
        try await store.waitUntil(count: 3)
        #expect(store.writes == [14, 16, 17])
        #expect(store.mostInFlight == 1)
        store.end()
        try await Fixture.waitUntil { model.pending == nil }
        #expect(store.value == 17)
        #expect(model.status.error == nil)
    }

    @Test func stepperShowsWhatTheStoreKept() async throws {
        let store = Store(31, keep: { min($0, 31) })
        let model = StepperModel()
        model.press(up: true, saved: store.value, setting: .fontSize, save: store.save)
        try await store.waitUntil(count: 1)
        #expect(model.pending == 32)
        store.end()
        try await Fixture.waitUntil { model.pending == nil }
        #expect(store.value == 31)
        #expect(model.status.error == nil)
    }

    @Test func stepperLastFailureShows() async throws {
        let store = Store(13)
        let model = StepperModel()
        model.press(up: true, saved: store.value, setting: .fontSize, save: store.save)
        try await store.waitUntil(count: 1)
        model.press(up: true, saved: store.value, setting: .fontSize, save: store.save)
        store.end(failing: true)
        try await store.waitUntil(count: 2)
        #expect(store.writes == [14, 15])
        #expect(model.status.error == nil)
        store.end(failing: true)
        try await Fixture.waitUntil { model.pending == nil }
        #expect(model.status.error == "s")
        #expect(store.value == 13)
    }

    @Test func existingSteppersBehaveAsBefore() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let size = StepperModel()
        let scrollback = StepperModel()
        let fontSize = settings.snapshot.terminalFontSize
        let lines = settings.snapshot.scrollback
        size.press(up: true, saved: settings.snapshot.terminalFontSize, setting: .fontSize) {
            try await settings.setTerminalFontSize($0)
        }
        scrollback.press(up: false, saved: settings.snapshot.scrollback, setting: .scrollback) {
            try await settings.setScrollback($0)
        }
        try await Fixture.waitUntil { size.pending == nil && scrollback.pending == nil }
        #expect(settings.snapshot.terminalFontSize == fontSize + 1)
        #expect(settings.snapshot.scrollback == lines - 1000)
        #expect(size.status.error == nil)
        #expect(scrollback.status.error == nil)
    }

    @Test func quickPressesWriteTheLastValue() async throws {
        let rig = MonitorRig()
        let store = rig.store
        let stub = rig.stub
        let (held, release) = AsyncStream<Void>.makeStream()
        defer { release.finish() }
        stub.script {
            $0.saves = [{ for await _ in held { return } }, { stub.script { $0.state.cpuLimit = 75 } }]
        }
        let model = StepperModel()
        for _ in 0..<3 {
            model.press(up: false, saved: store.limits.cpu, setting: .alertLimit, save: MonitorSection.rows[0].save(to: store))
        }
        try await Fixture.waitUntil { stub.count("setLimit") == 1 }
        #expect(model.pending == 75)
        release.yield()
        try await Fixture.waitUntil { model.pending == nil }
        #expect(stub.calls.filter { $0.hasPrefix("set") } == ["setLimit cpu 85", "setLimit cpu 75"])
        #expect(store.limits == MonitorLimits(cpu: 75, memory: 90, disk: 90))
        #expect(model.status.error == nil)
    }

    @Test func eachRowWritesItsOwnMetric() async throws {
        let rows = MonitorSection.rows
        #expect(rows.map(\.metric) == [.cpu, .memory, .disk])
        #expect(rows.map(\.identifier) == ["settings-monitor-cpu", "settings-monitor-memory", "settings-monitor-disk"])
        #expect(rows.map(\.titleID) == ["ui-monitor-cpu-limit", "ui-monitor-memory-limit", "ui-monitor-disk-limit"])
        #expect(rows.map { $0.value(MonitorLimits(cpu: 80, memory: 70, disk: 60)) } == [80, 70, 60])
        let rig = MonitorRig()
        for (row, name) in zip(rows, ["cpu", "memory", "disk"]) {
            rig.stub.forget()
            try await bounded { try await row.save(to: rig.store)(55) }
            #expect(rig.stub.calls.filter { $0.hasPrefix("set") } == ["setLimit \(name) 55"])
        }
    }

    @Test func aFailedLimitShowsItsReason() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let monitor = stores.monitor
        let model = StepperModel()
        #expect(monitor.limits == MonitorLimits(cpu: 85, memory: 85, disk: 85))
        var expected: String?
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        do {
            try await bounded { try await monitor.setLimit(.cpu, percent: 80) }
        } catch let AppError.Failed(message) {
            expected = message
        }
        let message = try #require(expected)
        #expect(!message.isEmpty)
        #expect(monitor.limits == MonitorLimits(cpu: 80, memory: 85, disk: 85))
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        model.press(up: false, saved: monitor.limits.cpu, setting: .alertLimit, save: MonitorSection.rows[0].save(to: monitor))
        try await Fixture.waitUntil { model.pending == nil }
        #expect(model.status.error == message)
        #expect(monitor.limits == MonitorLimits(cpu: 75, memory: 85, disk: 85))
        #expect(fixture.app.monitor().summary().limits.cpu == 75)
    }

    @Test func limitsCanChangeWhileTheSwitchIsOff() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        let monitor = stores.monitor
        try await bounded { try await monitor.setEnabled(false) }
        try await bounded { try await monitor.setLimit(.cpu, percent: 80) }
        #expect(monitor.limits == MonitorLimits(cpu: 80, memory: 85, disk: 85))
        #expect(!monitor.enabled)
    }

    @Test func rowStateOutlivesNavigation() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let model = fixture.model
        let state = WindowState()
        let stores = Stores(app: fixture.app, model: model, bridge: fixture.bridge)
        let hosting = NSHostingView(
            rootView: Shell(model: model, registry: ShortcutRegistry(), sessions: stores.sessions)
                .environment(model.settings).environment(state).environment(model)
                .environment(stores.sessions).environment(stores.hosts).environment(stores.editor).environment(stores.keys)
                .environment(stores.importer).environment(stores.prompts)
                .environment(stores.forwards).environment(stores.commands).environment(stores.files).environment(stores.documents).environment(stores.transfers)
                .environment(stores.ai).environment(stores.containers).environment(stores.monitor).environment(stores.activity).environment(stores.costs).environment(stores.plugins)
        )
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        let show = { (page: AppPage) in
            model.page = page
            hosting.layoutSubtreeIfNeeded()
        }
        let store = Store(13)
        let press = { (up: Bool) in
            state.settingsRows.stepper("terminal-font-size").press(up: up, saved: store.value, setting: .fontSize, save: store.save)
        }
        show(.settings)
        press(true)
        press(true)
        try await store.waitUntil(count: 1)
        let theme = state.settingsRows.status("theme")
        theme.finish(theme.start(), error: "e")
        show(.overview)
        show(.settings)
        press(true)
        store.end()
        try await store.waitUntil(count: 2)
        store.end()
        try await Fixture.waitUntil { state.settingsRows.stepper("terminal-font-size").pending == nil }
        #expect(store.writes == [14, 16])
        #expect(store.mostInFlight == 1)
        #expect(store.value == 16)
        #expect(state.settingsRows.status("theme").error == "e")
        let render = {
            hosting.layoutSubtreeIfNeeded()
            let bitmap = hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds)!
            hosting.cacheDisplay(in: hosting.bounds, to: bitmap)
            return bitmap.tiffRepresentation!
        }
        let clean = render()
        let language = state.settingsRows.status("language")
        language.finish(language.start(), error: "language-failed")
        show(.overview)
        show(.settings)
        try await Fixture.waitUntil { render() != clean }
    }

    @Test func theEditorAppIsSavedAndCleared() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        #expect(settings.snapshot.editorApp == "")
        #expect(await settings.setEditorApp("/Applications/Some.app").message == nil)
        #expect(settings.snapshot.editorApp == "/Applications/Some.app")
        #expect(await settings.setEditorApp("").message == nil)
        #expect(settings.snapshot.editorApp == "")
        #expect(await settings.setEditorApp("/Applications/Some.app").message == nil)
        #expect(await settings.setEditorApp("Applications/Other.app").message?.isEmpty == false)
        #expect(settings.snapshot.editorApp == "/Applications/Some.app")
    }

    @Test func theFileOpenerIsSaved() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let row = OpenerSetting(settings: fixture.model.settings, status: PickStatus())
        #expect(row.selected == "built-in" && row.choices.map(\.value) == ["built-in", "external"])
        for value in ["external", "built-in"] {
            await row.pick(value).value
            #expect(row.selected == value && row.status.error == nil)
        }
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        await row.pick("external").value
        #expect(row.status.error != nil)
    }

    @Test func theEditorRowChoosesAndResets() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let picker = PickerDouble("/Applications/Some.app")
        let row = EditorSetting(settings: fixture.model.settings, picker: picker, status: PickStatus())
        #expect(row.name == L("ui-settings-editor-default"))
        #expect(!row.chosen)
        await row.choose()
        #expect(picker.asked.count == 1)
        #expect(picker.asked.last?.directory == false)
        #expect(picker.asked.last?.types == [.application])
        #expect(row.name == "Some")
        #expect(row.chosen)
        #expect(row.status.error == nil)
        picker.answer = nil
        await row.choose()
        #expect(picker.asked.count == 2)
        #expect(row.name == "Some")
        #expect(fixture.model.settings.snapshot.editorApp == "/Applications/Some.app")
        try await fixture.model.settings.setEditorApp("/Applications/Editor.beta").get()
        #expect(row.name == "Editor.beta")
        await row.reset()
        #expect(row.name == L("ui-settings-editor-default"))
        #expect(!row.chosen)
        #expect(fixture.model.settings.snapshot.editorApp == "")
        #expect(row.status.error == nil)
    }

    @Test func longDropdownTitleFitsRow() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let title = String(repeating: "Very Long Theme Title ", count: 20)
        let dropdown = Dropdown(
            titleID: "ui-theme", identifier: "theme",
            choices: [Choice(value: "long", title: title, identifier: "theme-long")], selected: "long"
        ) { _ in }
        let row = SettingRow(titleID: "ui-theme", error: nil) { dropdown }
        func width(_ view: some View, proposed: CGFloat) -> CGFloat {
            NSHostingController(rootView: view.environment(fixture.model.settings))
                .sizeThatFits(in: CGSize(width: proposed, height: 400)).width
        }
        let narrow = 160 * CGFloat(fixture.model.settings.theme.metrics.scale)
        #expect(width(row, proposed: 480) <= 480)
        #expect(width(dropdown, proposed: narrow) <= narrow)
    }

    @Test func dropdownSkipsDisabled() {
        let choices = [
            Choice(value: "dark", title: "Dark", identifier: "theme-dark"),
            Choice(value: "broken", title: "broken", identifier: "theme-broken", enabled: false),
            Choice(value: "alt", title: "Alt", identifier: "theme-alt"),
        ]
        #expect(Dropdown.step(from: "dark", down: true, in: choices) == "alt")
        #expect(Dropdown.step(from: "alt", down: false, in: choices) == "dark")
        #expect(Dropdown.step(from: "alt", down: true, in: choices) == "alt")
        #expect(Dropdown.step(from: nil, down: true, in: choices) == "dark")
        #expect(Dropdown.step(from: nil, down: false, in: choices) == "alt")
    }

    @Test func dropdownPlacement() {
        let bounds = CGSize(width: 800, height: 400)
        let place = { (button: CGRect, size: CGSize) in Dropdown.listFrame(button: button, size: size, gap: 2, bounds: bounds) }
        let middle = CGRect(x: 40, y: 100, width: 80, height: 28)
        #expect(place(middle, CGSize(width: 160, height: 100)) == CGRect(x: 40, y: 130, width: 160, height: 100))
        let low = CGRect(x: 40, y: 350, width: 80, height: 28)
        #expect(place(low, CGSize(width: 160, height: 100)) == CGRect(x: 40, y: 248, width: 160, height: 100))
        let right = CGRect(x: 740, y: 100, width: 50, height: 28)
        #expect(place(right, CGSize(width: 160, height: 100)) == CGRect(x: 640, y: 130, width: 160, height: 100))
        let tall = place(CGRect(x: 40, y: 150, width: 80, height: 28), CGSize(width: 160, height: 336))
        #expect(tall == CGRect(x: 40, y: 180, width: 160, height: 220))
        let tallHigh = place(CGRect(x: 40, y: 250, width: 80, height: 28), CGSize(width: 160, height: 336))
        #expect(tallHigh == CGRect(x: 40, y: 0, width: 160, height: 248))
        for frame in [tall, tallHigh] {
            #expect(frame.minY >= 0 && frame.maxY <= bounds.height && frame.maxX <= bounds.width)
        }
    }
}

@MainActor private final class Store {
    private(set) var value: UInt32
    private(set) var writes: [UInt32] = []
    private(set) var mostInFlight = 0
    private let keep: (UInt32) -> UInt32
    private var gates: [CheckedContinuation<Bool, Never>] = []
    private var inFlight = 0

    init(_ value: UInt32, keep: @escaping (UInt32) -> UInt32 = { $0 }) {
        self.value = value
        self.keep = keep
    }

    func save(_ requested: UInt32) async throws {
        writes.append(requested)
        inFlight += 1
        mostInFlight = max(mostInFlight, inFlight)
        let failing = await withCheckedContinuation { gates.append($0) }
        inFlight -= 1
        if failing { throw AppError.Failed(message: "s") }
        value = keep(requested)
    }

    func end(failing: Bool = false) {
        if !gates.isEmpty { gates.removeFirst().resume(returning: failing) }
    }

    func waitUntil(count: Int) async throws {
        try await Fixture.waitUntil { self.writes.count == count && !self.gates.isEmpty }
    }
}

@MainActor private final class Outcome {
    var done = false
    var error: (any Error)?
}

@MainActor private func bounded(_ work: @escaping @MainActor () async throws -> Void) async throws {
    let outcome = Outcome()
    Task {
        do { try await work() } catch { outcome.error = error }
        outcome.done = true
    }
    try await Fixture.waitUntil { outcome.done }
    if let error = outcome.error { throw error }
}
