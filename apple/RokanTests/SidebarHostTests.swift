// Hosted tests of sidebar persistence and search shortcuts. The sidebar table's focus traversal depends
// on system keyboard navigation, so SidebarTableTests drives tree keys directly.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
import RokanViews
import Testing

@MainActor @Suite(.serialized) struct SidebarHostTests {
    private func present(_ fixture: Fixture, model: AppModel) -> AppDelegate {
        let delegate = AppDelegate()
        delegate.present(model, stores: Stores(app: fixture.app, model: model, bridge: fixture.bridge), saveFrame: false, reduceMotion: { false })
        return delegate
    }

    private func field(_ identifier: String, in window: NSWindow) -> NSTextField? {
        window.contentView?.layoutSubtreeIfNeeded()
        var stack = [window.contentView].compactMap { $0 }
        while let view = stack.popLast() {
            if let field = view as? NSTextField, field.accessibilityIdentifier() == identifier { return field }
            stack += view.subviews
        }
        return nil
    }

    private func press(_ key: String, keyCode: UInt16) -> Bool {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: 0, context: nil,
            characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: keyCode
        )!
        return NSApp.mainMenu!.performKeyEquivalent(with: event)
    }

    private func focused(_ field: NSTextField?, in window: NSWindow) -> Bool {
        guard let editor = field?.currentEditor() else { return false }
        return window.firstResponder === editor
    }

    @Test func shortcuts() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let delegate = present(fixture, model: fixture.model)
        let window = try #require(delegate.windowController?.window)
        try await fixture.waitUntil { field("global-search", in: window) != nil && field("sidebar-filter", in: window) != nil }
        try await Task.sleep(for: .milliseconds(100))
        #expect(!focused(field("global-search", in: window), in: window))
        #expect(!focused(field("sidebar-filter", in: window), in: window))

        #expect(press("k", keyCode: 40))
        try await fixture.waitUntil { focused(field("global-search-input", in: window), in: window) }

        let settings = fixture.model.settings
        #expect(press("b", keyCode: 11))
        try await fixture.waitUntil { settings.layouts["overview"]?.leading.collapsed == true }
        try await fixture.waitUntil { field("sidebar-filter", in: window) == nil }
        #expect(settings.layout(page: "terminal") == nil)

        let model = AppModel(app: fixture.app, bridge: fixture.bridge)
        let rebuilt = present(fixture, model: model)
        let second = try #require(rebuilt.windowController?.window)
        try await fixture.waitUntil { field("global-search", in: second) != nil }
        #expect(field("sidebar-filter", in: second) == nil)
        model.page = .terminal
        try await fixture.waitUntil { field("sidebar-filter", in: second) != nil }
        withExtendedLifetime((delegate, rebuilt)) {}
    }
}
