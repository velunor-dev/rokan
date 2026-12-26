// Tests AppKit mapping, recording and conflict resolution. Feed events directly to the recorder
// to bypass application event routing.
import AppKit
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private final class CountingSettings: SettingsModel, @unchecked Sendable {
    let reads = OSAllocatedUnfairLock(initialState: 0)

    override func listedShortcuts(registered: [ShortcutAction], globalOnly: Bool) -> [Shortcut] {
        reads.withLock { $0 += 1 }
        return super.listedShortcuts(registered: registered, globalOnly: globalOnly)
    }
}

@MainActor struct ShortcutsTests {
    @Test func listingOnlyReadsChangedBindingsOrRegistrations() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let model = CountingSettings(unsafeFromHandle: fixture.app.settings().uniffiCloneHandle())
        let settings = SettingsStore(model: model, bridge: fixture.bridge)
        let registry = ShortcutRegistry()
        registry.register(.find) {}
        #expect(registry.listed(in: settings).count == 1)
        let recorder = ShortcutRecorder()
        recorder.start(.find, settings: settings, rows: SettingsRows())
        _ = registry.listed(in: settings)
        recorder.cancel()
        _ = registry.listed(in: settings)
        #expect(model.reads.withLock { $0 } == 1)
        registry.register(.lock) {}
        #expect(registry.listed(in: settings).count == 2)
        try await settings.setShortcut(.find, key: "", modifiers: [])
        #expect(registry.listed(in: settings).first { $0.action == .find }?.key == "")
        #expect(model.reads.withLock { $0 } == 3)
    }

    private func key(_ characters: String, _ flags: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: 0, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: 0
        )!
    }

    private func entry(_ settings: SettingsStore, _ action: ShortcutAction) -> (String, Set<Modifier>)? {
        settings.shortcuts.first { $0.action == action }.map { ($0.key, Set($0.modifiers)) }
    }

    @Test func keyPressesReadInTheTablesVocabulary() {
        let cases: [(NSEvent, String, [Modifier])] = [
            (key("\u{19}", [.control, .shift]), "Tab", [.shift, .control]),
            (key("\u{F708}", .command), "F5", [.primary]),
            (key("\u{F702}", [.command, .option]), "Left", [.primary, .alt]),
            (key(" ", .control), "Space", [.control]),
        ]
        for (event, name, modifiers) in cases {
            let read = Shortcut.keys(of: event)
            #expect(read.key == name && read.modifiers == modifiers, "\(name)")
        }
        let f5 = Shortcut(group: .terminal, action: .find, key: "F5", modifiers: [.shift], context: .global)
        #expect(f5.keyEquivalent == "\u{F708}" && f5.modifierFlags == .shift)
        #expect(Shortcut(group: .terminal, action: .find, key: "Left", modifiers: [], context: .global).keyEquivalent == "\u{F702}")
        #expect(Shortcut(group: .terminal, action: .find, key: "K", modifiers: [.primary, .alt], context: .global).modifierFlags == [.command, .option])
        #expect(ShortcutsSection.keyLabel(Shortcut(group: .terminal, action: .find, key: "PageUp", modifiers: [.primary, .control], context: .global)) == "⌃⌘⇞")
        #expect(ShortcutsSection.keyLabel(Shortcut(group: .terminal, action: .find, key: "", modifiers: [], context: .global)) == "")
    }

    @Test func theRecorderSavesCancelsClearsAndRefuses() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let rows = SettingsRows()
        let recorder = ShortcutRecorder()
        let registry = ShortcutRegistry()
        registry.register(.find) {}
        defer { recorder.cancel() }
        #expect(!recorder.handle(key("g", .command)))

        recorder.start(.find, settings: settings, rows: rows)
        #expect(recorder.recording == .find)
        #expect(recorder.handle(key("g", [.command, .option])))
        #expect(recorder.action == nil)
        try await fixture.waitUntil { entry(settings, .find)?.0 == "G" && !recorder.saving }
        #expect(entry(settings, .find)?.1 == [.primary, .alt])
        #expect(registry.handled(in: settings).map(\.keyEquivalent) == ["g"])

        recorder.start(.find, settings: settings, rows: rows)
        #expect(recorder.handle(key("k")))
        guard case .recording(refused: let reason?) = recorder.state else { Issue.record("not refused"); return }
        #expect(!reason.isEmpty && recorder.recording == .find)
        #expect(recorder.handle(key("\u{1b}")))
        #expect(recorder.action == nil && entry(settings, .find)?.0 == "G")

        recorder.start(.find, settings: settings, rows: rows)
        #expect(recorder.handle(key("", .command)))
        guard case .recording(refused: let empty?) = recorder.state else { Issue.record("an empty press not refused"); return }
        #expect(!empty.isEmpty && entry(settings, .find)?.0 == "G")
        #expect(recorder.handle(key("\u{7f}")))
        #expect(recorder.saving)
        recorder.start(.toggleSidebar, settings: settings, rows: rows)
        #expect(recorder.action == nil)
        try await fixture.waitUntil { entry(settings, .find)?.0 == "" && !recorder.saving }
        #expect(registry.handled(in: settings).map(\.keyEquivalent) == [""])
        #expect(settings.shortcut(.find) == nil)
    }

    @Test func aConflictIsReplacedOrCancelled() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let rows = SettingsRows()
        let recorder = ShortcutRecorder()
        defer { recorder.cancel() }

        recorder.start(.toggleSidebar, settings: settings, rows: rows)
        #expect(recorder.handle(key("k", .command)))
        #expect(recorder.state == .conflict(key: "K", modifiers: [.primary], actions: [.globalSearch]))
        #expect(recorder.recording == nil && recorder.action == .toggleSidebar)
        #expect(!recorder.handle(key("x", .command)))
        recorder.cancel()
        #expect(entry(settings, .toggleSidebar)?.0 == "B" && entry(settings, .globalSearch)?.0 == "K")

        recorder.start(.find, settings: settings, rows: rows)
        #expect(recorder.handle(key("j", .command)))
        #expect(recorder.state == .conflict(key: "J", modifiers: [.primary], actions: [.toggleBottomPanel]))
        recorder.replace()
        try await fixture.waitUntil { entry(settings, .find)?.0 == "J" }
        #expect(entry(settings, .toggleBottomPanel)?.0 == "")
        #expect(recorder.action == nil)

        try await fixture.waitUntil { !recorder.saving }
        recorder.record(.toggleBottomPanel, key: "J", modifiers: [.primary], settings: settings, rows: rows)
        #expect(recorder.state == .conflict(key: "J", modifiers: [.primary], actions: [.find]))
        #expect(recorder.handle(key("\u{1b}")))
        #expect(recorder.action == nil && entry(settings, .find)?.0 == "J")
    }

    @Test func theCategoryRecordsRestoresAndResets() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        let host = TestStatusHost()
        defer {
            host.close()
            fixture.model.shutdown()
        }
        let settings = fixture.model.settings
        let window = WindowState()
        let registry = ShortcutRegistry()
        for action in [ShortcutAction.find, .globalSearch, .toggleSidebar, .movePaneLeft] { registry.register(action) {} }
        window.settingsCategory = .shortcuts
        host.window.setContentSize(NSSize(width: 1100, height: 800))
        host.present(NSHostingView(rootView: SettingsPage(registry: registry)
            .frame(maxWidth: .infinity, maxHeight: .infinity).dropdownHost()
            .environment(settings).environment(fixture.model).environment(window)
            .environment(stores.keys).environment(stores.importer).environment(stores.pins).environment(stores.hosts)
            .environment(stores.forwards).environment(stores.monitor)))
        defer { window.shortcutRecorder.cancel() }
        #expect(host.element("shortcut-toggleBottomPanel") == nil)
        #expect(host.element("shortcuts-reset-all").map(AX.enabled) == false)

        try host.press("shortcut-find")
        #expect(window.shortcutRecorder.recording == .find)
        try await fixture.waitUntil { host.element("shortcut-find").map(AX.value) == L("ui-shortcut-recording") }

        window.recordShortcut(.find, key: "K", modifiers: [.primary], settings: settings)
        try await fixture.waitUntil { host.element("shortcut-replace") != nil }
        #expect(host.element("shortcut-find").map(AX.value) == "⌘K")
        try host.press("shortcut-replace")
        try await fixture.waitUntil { entry(settings, .find)?.0 == "K" && entry(settings, .globalSearch)?.0 == "" }
        try await fixture.waitUntil { host.element("shortcut-globalSearch").map(AX.value) == L("ui-shortcut-none") }
        #expect(host.element("shortcut-find").map(AX.value) == "⌘K")

        try await fixture.waitUntil { host.element("shortcut-reset-globalSearch").map(AX.enabled) == true }
        try host.press("shortcut-reset-globalSearch")
        try await fixture.waitUntil { host.element("shortcut-replace") != nil }
        try host.press("shortcut-cancel")
        try await fixture.waitUntil { host.element("shortcut-replace") == nil }

        try await settings.setShortcut(.movePaneLeft, key: "F6", modifiers: [])
        try await fixture.waitUntil { host.element("shortcut-reset-movePaneLeft").map(AX.enabled) == true }
        try host.press("shortcut-reset-movePaneLeft")
        try await fixture.waitUntil { entry(settings, .movePaneLeft)?.0 == "" && !window.shortcutRecorder.saving }
        #expect(window.shortcutRecorder.action == nil)

        let failed = window.settingsRows.status("shortcut-\(ShortcutAction.find)")
        fixture.app.mockFailNext(call: MockCall.saveSettings)
        window.shortcutRecorder.record(.find, key: "F8", modifiers: [], settings: settings, rows: window.settingsRows)
        try await fixture.waitUntil { failed.error != nil && !window.shortcutRecorder.saving }

        try host.press("shortcuts-reset-all")
        #expect(failed.error == nil)
        try await fixture.waitUntil { settings.shortcuts == shortcuts() }
        try await fixture.waitUntil { host.element("shortcuts-reset-all").map(AX.enabled) == false }
    }
}
