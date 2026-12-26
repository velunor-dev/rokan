// Tests terminal search results, navigation and focus. Package tests lack the app menu, so only dispatch
// the global zoom shortcut after confirming the window did not consume the key equivalent.
import AppKit
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct SearchTests {
    @MainActor struct Page {
        let fixture: Fixture
        let store: SessionsStore
        let transfers: TransfersStore
        let state: WindowState
        let registry: ShortcutRegistry
        let hosting: NSView
        let window: NSWindow

        static func make() async throws -> Page {
            let fixture = try await Fixture.make(Fixture.populated)
            let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
            let transfers = TransfersStore(transfers: fixture.app.transfers(), bridge: fixture.bridge)
            let state = WindowState()
            state.terminalReduceMotion = { false }
            let registry = ShortcutRegistry()
            let page = TerminalPage(store: store, registry: registry)
                .environment(fixture.model.settings)
                .environment(fixture.model)
                .environment(state)
                .environment(transfers)
                .environment(MonitorStore(monitor: fixture.app.monitor(), bridge: fixture.bridge))
                .environment(PromptsStore(prompts: fixture.app.prompts(), bridge: fixture.bridge))
                .environment(CommandsStore(commands: fixture.app.commands(), bridge: fixture.bridge))
            let hosting = NSHostingView(rootView: page)
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = hosting
            return Page(fixture: fixture, store: store, transfers: transfers, state: state, registry: registry, hosting: hosting, window: window)
        }

        func open(fed text: String) async throws -> String {
            let id = store.openLocal()
            try await fixture.waitUntil { store.snapshot.sessions.first { $0.id == id }?.status == .connected }
            #expect(fixture.app.mockFeed(session: id, bytes: Data(text.utf8)))
            update()
            return id
        }

        func update() {
            hosting.layoutSubtreeIfNeeded()
        }

        func view(_ id: String) throws -> TerminalView {
            let session = try #require(store.snapshot.sessions.first { $0.id == id })
            return state.terminals(store: store, transfers: transfers, model: fixture.model, registry: registry).view(for: session)
        }

        var field: NSTextField? {
            Self.descendants(of: hosting).first { $0.accessibilityIdentifier() == "search-field" } as? NSTextField
        }

        func editor() throws -> NSTextView {
            let editor = try #require(window.firstResponder as? NSTextView)
            #expect(editor.delegate === field)
            return editor
        }

        func openSearch(typing text: String) throws {
            state.search.open()
            update()
            try editor().insertText(text, replacementRange: NSRange(location: NSNotFound, length: 0))
        }

        private static func descendants(of view: NSView) -> [NSView] {
            view.subviews.flatMap { [$0] + descendants(of: $0) }
        }
    }

    static let lines = "foo 1\r\nbar\r\nfoo 2"

    static func rows(_ view: TerminalView, _ flag: UInt32) -> [String] {
        view.handle?.withFrame { f in
            let frame = f.pointee
            let cols = Int(frame.cols)
            return (0..<Int(frame.rows)).compactMap { row -> String? in
                let cells = (0..<cols).map { frame.cells[row * cols + $0] }
                guard cells.contains(where: { $0.flags & flag != 0 }) else { return nil }
                let scalars = cells.compactMap { $0.ch == 0 ? nil : Unicode.Scalar($0.ch) }
                return String(String.UnicodeScalarView(scalars)).trimmingCharacters(in: .whitespaces)
            }
        } ?? []
    }

    @Test func matchesAndNext() async throws {
        let s = try await TerminalViewTests.scene()
        defer { s.close() }
        s.feed(Self.lines)
        let search = TerminalSearch()
        search.update("foo", in: s.view)
        #expect(search.problem == nil)
        #expect(Self.rows(s.view, ROKAN_CELL_SEARCH_MATCH) == ["foo 1", "foo 2"])
        let focused = { (forward: Bool) -> [String] in
            search.next(forward: forward, in: s.view)
            return Self.rows(s.view, ROKAN_CELL_SEARCH_FOCUSED)
        }
        #expect(focused(true) == ["foo 2"])
        #expect(search.position == "2 / 2")
        #expect(focused(true) == ["foo 1"])
        #expect(search.position == "1 / 2")
        #expect(focused(true) == ["foo 2"])
        #expect(focused(false) == ["foo 1"])
        #expect(focused(false) == ["foo 2"])
        #expect(search.problem == nil)
    }

    @Test func noMatch() async throws {
        let s = try await TerminalViewTests.scene()
        defer { s.close() }
        s.feed(Self.lines)
        let search = TerminalSearch()
        #expect(s.view.search("zzz"))
        search.update("zzz", in: s.view)
        #expect(search.problem == nil)
        #expect(!s.view.searchNext(forward: true))
        search.next(forward: true, in: s.view)
        #expect(search.problem == "ui-search-no-match")
    }

    @Test func invalidPatternAfterMatch() async throws {
        let s = try await TerminalViewTests.scene()
        defer { s.close() }
        s.feed(Self.lines)
        let search = TerminalSearch()
        search.update("foo", in: s.view)
        #expect(!Self.rows(s.view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        #expect(!s.view.search("("))
        search.update("(", in: s.view)
        search.next(forward: true, in: s.view)
        #expect(search.problem == "ui-search-invalid" && search.position == nil)
        #expect(Self.rows(s.view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
    }

    @Test func closedViewIgnoresSearch() async throws {
        let s = try await TerminalViewTests.scene()
        defer { s.close() }
        s.view.close()
        let calls = s.view.calls
        #expect(!s.view.search("foo"))
        #expect(!s.view.searchNext(forward: true))
        s.view.searchClear()
        #expect(s.view.calls == calls)
        #expect(!s.view.pump.active)
    }

    @Test func closeClearsAndRefocuses() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        let view = try p.view(try await p.open(fed: Self.lines))
        try p.openSearch(typing: "foo")
        #expect(Self.rows(view, ROKAN_CELL_SEARCH_MATCH) == ["foo 1", "foo 2"])
        try p.editor().doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        p.update()
        #expect(Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        #expect(p.window.firstResponder === view)
        #expect(!p.state.search.isOpen)
        #expect(p.field == nil)
    }

    @Test func paneSwitchClearsOld() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        let a = try await p.open(fed: Self.lines)
        let b = try #require(p.store.split(session: a, axis: .horizontal))
        p.store.focus(session: a)
        p.update()
        let view = try p.view(a)
        try p.openSearch(typing: "foo")
        #expect(!Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        p.store.focus(session: b)
        try await p.fixture.waitUntil {
            p.update()
            return !p.state.search.isOpen
        }
        #expect(Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        #expect(p.field == nil)
    }

    @Test func zoomShortcutInSearchField() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        let settings = p.fixture.model.settings
        p.registry.register(.zoomIn) { Task { @MainActor in try? await settings.zoomIn() } }
        p.registry.register(.terminalZoomIn) { Task { @MainActor in try? await settings.terminalZoomIn() } }
        let view = try p.view(try await p.open(fed: Self.lines))
        let fontSize = settings.snapshot.terminalFontSize
        try p.openSearch(typing: "foo")
        let zoom = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: p.window.windowNumber,
            context: nil, characters: "=", charactersIgnoringModifiers: "=", isARepeat: false, keyCode: 24
        )!
        #expect(!p.window.performKeyEquivalent(with: zoom))
        let menu = try #require(p.registry.handled(in: p.fixture.model.settings).first { $0.keyEquivalent == "=" && $0.modifierFlags == .command })
        p.registry.perform(menu.action)
        try await p.fixture.waitUntil { settings.snapshot.uiScale == 110 }
        #expect(settings.snapshot.terminalFontSize == fontSize)

        #expect(p.window.makeFirstResponder(view))
        #expect(p.window.performKeyEquivalent(with: zoom))
        try await p.fixture.waitUntil { settings.snapshot.terminalFontSize == fontSize + 1 }
        #expect(settings.snapshot.uiScale == 110)
    }

    @Test func toolbarAndShortcutOpenFind() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        p.registry.register(.find) { p.state.search.open() }
        let id = try await p.open(fed: Self.lines)
        let view = try p.view(id)
        let session = try #require(p.store.focusedSession)
        TerminalToolbar.run(.find, store: p.store, session: session, registry: p.registry, settings: p.fixture.model.settings, window: p.state, confirmer: AnsweringConfirmer(true))
        p.update()
        #expect(p.state.search.isOpen)
        #expect(p.field != nil)
        try p.editor().doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        p.update()
        #expect(!p.state.search.isOpen)
        #expect(p.window.firstResponder === view)

        let find = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: p.window.windowNumber,
            context: nil, characters: "f", charactersIgnoringModifiers: "f", isARepeat: false, keyCode: 3
        )!
        #expect(!p.window.performKeyEquivalent(with: find))
        let menu = try #require(p.registry.handled(in: p.fixture.model.settings).first { $0.keyEquivalent == "f" && $0.modifierFlags == .command })
        p.registry.perform(menu.action)
        p.update()
        #expect(p.state.search.isOpen)
        #expect(p.field != nil)
        _ = try p.editor()
    }

    @Test func shiftReturnBackward() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        let view = try p.view(try await p.open(fed: Self.lines + "\r\nfoo 3"))
        try p.openSearch(typing: "foo")
        let key = { (flags: NSEvent.ModifierFlags) -> [String] in
            p.window.sendEvent(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: p.window.windowNumber,
                context: nil, characters: "\r", charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36
            )!)
            return Self.rows(view, ROKAN_CELL_SEARCH_FOCUSED)
        }
        let first = key([])
        let second = key([])
        #expect(first.count == 1 && second.count == 1 && first != second)
        #expect(key(.shift) == first)
        #expect(p.state.search.problem == nil)
    }

    @Test func leaveAndReturn() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let transfers = TransfersStore(transfers: fixture.app.transfers(), bridge: fixture.bridge)
        let state = WindowState()
        let registry = ShortcutRegistry()
        let shown = Shown()
        let root = Switch(shown: shown, store: store, registry: registry)
            .environment(fixture.model.settings)
            .environment(fixture.model)
            .environment(state)
            .environment(transfers)
            .environment(MonitorStore(monitor: fixture.app.monitor(), bridge: fixture.bridge))
            .environment(PromptsStore(prompts: fixture.app.prompts(), bridge: fixture.bridge))
            .environment(CommandsStore(commands: fixture.app.commands(), bridge: fixture.bridge))
        let hosting = NSHostingView(rootView: root)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 960, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = hosting
        let id = store.openLocal()
        try await fixture.waitUntil { store.snapshot.sessions.first { $0.id == id }?.status == .connected }
        #expect(fixture.app.mockFeed(session: id, bytes: Data(Self.lines.utf8)))
        hosting.layoutSubtreeIfNeeded()
        let view = state.terminals(store: store, transfers: transfers, model: fixture.model, registry: registry)
            .view(for: try #require(store.focusedSession))
        state.search.open()
        hosting.layoutSubtreeIfNeeded()
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText("foo", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        let field = { Self.descendants(of: hosting).contains { $0.accessibilityIdentifier() == "search-field" } }
        shown.page = false
        try await fixture.waitUntil {
            hosting.layoutSubtreeIfNeeded()
            return !state.search.isOpen
        }
        #expect(Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
        shown.page = true
        try await fixture.waitUntil {
            hosting.layoutSubtreeIfNeeded()
            return Self.descendants(of: hosting).contains { $0 is TerminalView }
        }
        #expect(!state.search.isOpen)
        #expect(!field())
        #expect(Self.rows(view, ROKAN_CELL_SEARCH_MATCH).isEmpty)
    }

    @Test func generationChangeDismisses() async throws {
        let p = try await Page.make()
        defer { p.fixture.model.shutdown() }
        let id = p.store.connect(connection: try await p.fixture.firstConnectionID)
        try await p.fixture.waitUntil { p.store.focusedSession?.status == .connected }
        let generation = try #require(p.store.focusedSession).generation
        p.update()
        try p.openSearch(typing: "foo")
        #expect(p.state.search.isOpen)
        #expect(p.fixture.app.mockExit(session: id))
        try await p.fixture.waitUntil {
            if case .exited = p.store.focusedSession?.status { return true }
            return false
        }
        p.update()
        #expect(p.state.search.isOpen)
        p.store.reconnect(session: id)
        try await p.fixture.waitUntil { p.store.focusedSession?.generation == generation + 1 }
        try await p.fixture.waitUntil {
            p.update()
            return !p.state.search.isOpen
        }
        #expect(p.field == nil)
    }

    @MainActor @Observable final class Shown {
        var page = true
    }

    private struct Switch: View {
        let shown: Shown
        let store: SessionsStore
        let registry: ShortcutRegistry

        var body: some View {
            if shown.page { TerminalPage(store: store, registry: registry) } else { Color.clear }
        }
    }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}
