// An offscreen window over the real stores for views that open dialogs, take text or answer keys. Only a window without a
// title bar passes synthetic clicks on to SwiftUI while the app is not active.
//
// AppKit follows the mouse for the whole process: a click in the window of another suite is lost while a button is held.
// So from the press to the release nothing is awaited. `turn` runs the loop meanwhile, which does not run other tests.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct StoreScene: HostedScene {
    let fixture: Fixture
    let stores: Stores
    let window = WindowState()
    let pasteboard = RecordingPasteboard()
    let confirmer = AnsweringConfirmer(true)
    let hosting = NSHostingView(rootView: AnyView(EmptyView()))
    let frame: NSWindow

    static func make(_ scenario: MockScenario = Fixture.showcase, kind: RokanCore.App.Type = RokanCore.App.self) async throws -> StoreScene {
        let (fixture, stores) = try await Fixture.stores(scenario, kind: kind)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let frame = NSWindow(
            contentRect: NSRect(x: -20000, y: -20000, width: 1000, height: 900), styleMask: .borderless, backing: .buffered, defer: false
        )
        frame.isReleasedWhenClosed = false
        AX.enable(true)
        let scene = StoreScene(fixture: fixture, stores: stores, frame: frame)
        scene.window.size = CGSize(width: 1440, height: 900)
        scene.hosting.sizingOptions = []
        frame.contentView = scene.hosting
        frame.orderFrontRegardless()
        return scene
    }

    func show(_ view: some View) {
        hosting.rootView = AnyView(
            view.dropdownHost()
                .environment(fixture.model).environment(fixture.model.settings).environment(window)
                .environment(stores.hosts).environment(stores.sessions).environment(stores.monitor).environment(stores.manage)
                .environment(stores.editor).environment(stores.importer).environment(stores.keys).environment(stores.forwards)
                .environment(stores.prompts).environment(stores.documents).environment(stores.processes).environment(stores.containers).environment(stores.costs).environment(stores.plugins)
                .environment(\.pasteboard, pasteboard).environment(\.confirmer, confirmer)
                .environment(\._accessibilityReduceMotion, false)
        )
    }

    var actions: HostActions {
        HostActions(
            model: fixture.model, pins: fixture.model.pins, hosts: stores.hosts, editor: stores.editor, keys: stores.keys,
            settings: fixture.model.settings, window: window, status: window.overviewStatus, confirmer: confirmer, pasteboard: pasteboard
        )
    }

    func element(_ id: String) -> NSObject? { AX.find(id, in: frame) }

    var menu: Bool { AX.all(in: frame).contains { (AX.get($0, "accessibilityIdentifier") as? String)?.hasPrefix("host-action-") == true } }

    func press(_ id: String) async throws {
        try await until { element(id).map(AX.enabled) == true }
        AX.press(try #require(element(id)))
    }

    func shown(_ id: String) -> NSObject? { AX.find(id, in: frame.attachedSheet) }

    func pressSheet(_ id: String) async throws {
        try await until { shown(id).map(AX.enabled) == true }
        AX.press(try #require(shown(id)))
    }

    func field(_ id: String) -> NSTextField? {
        guard let place = element(id).map(AX.frame) else { return nil }
        return hosting.testDescendants.lazy.compactMap { $0 as? NSTextField }.first {
            $0.isEditable && place.intersects(frame.convertToScreen($0.convert($0.bounds, to: nil)))
        }
    }

    func type(_ text: String, into id: String) async throws {
        try await until { field(id) != nil }
        let field = try #require(field(id))
        if field.currentEditor() == nil { #expect(frame.makeFirstResponder(field)) }
        let editor = try #require(field.currentEditor() as? NSTextView)
        editor.selectAll(nil)
        editor.insertText(text, replacementRange: editor.selectedRange())
        commitFrame()
    }

    func enter(_ id: String) throws {
        try #require(field(id)?.currentEditor() as? NSTextView).doCommand(by: #selector(NSResponder.insertNewline(_:)))
    }

    private func center(_ id: String) throws -> NSPoint {
        let place = try #require(element(id).map(AX.frame))
        return frame.convertPoint(fromScreen: NSPoint(x: place.midX, y: place.midY))
    }

    func click(_ id: String) throws { try click(at: center(id)) }

    func hover(_ id: String) throws { hosting.mouseEntered(with: try event(.mouseMoved, at: center(id))) }

    func click(at point: NSPoint) throws {
        try mouse(.leftMouseDown, at: point)
        try mouse(.leftMouseUp, at: point)
    }

    func rightClick(at point: NSPoint) throws {
        for type in [NSEvent.EventType.rightMouseDown, .rightMouseUp] { NSApplication.shared.sendEvent(try event(type, at: point)) }
        commitFrame()
    }

    func mouse(_ type: NSEvent.EventType, at point: NSPoint) throws {
        let event = try event(type, at: point)
        FocusVisible.shared.note(event)
        frame.sendEvent(event)
    }

    func turn(_ seconds: Double = 0.1) {
        RunLoop.current.run(until: Date(timeIntervalSinceNow: seconds))
        commitFrame()
    }

    func event(_ type: NSEvent.EventType, at point: NSPoint, clicks: Int = 1) throws -> NSEvent {
        try #require(NSEvent.mouseEvent(
            with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: frame.windowNumber,
            context: nil, eventNumber: 0, clickCount: clicks, pressure: type == .leftMouseUp ? 0 : 1
        ))
    }

    @discardableResult func note(_ character: Int, _ code: Int, in window: NSWindow) throws -> NSEvent {
        let text = String(UnicodeScalar(character)!)
        let event = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
            context: nil, characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: UInt16(code)
        ))
        FocusVisible.shared.note(event)
        return event
    }

    func key(_ character: Int, _ code: Int, in sheet: NSWindow? = nil) throws {
        let window = sheet ?? frame
        let event = try note(character, code, in: window)
        if sheet?.performKeyEquivalent(with: event) != true { window.sendEvent(event) }
        commitFrame()
    }

    func color(at point: NSPoint) throws -> NSColor {
        let place = hosting.convert(frame.convertFromScreen(NSRect(origin: point, size: NSSize(width: 1, height: 1))), from: nil)
        let bitmap = try #require(hosting.bitmapImageRepForCachingDisplay(in: place))
        hosting.cacheDisplay(in: place, to: bitmap)
        return try #require(bitmap.colorAt(x: 0, y: 0)?.usingColorSpace(.sRGB))
    }

    func close() {
        AX.enable(false)
        fixture.close(frame)
    }
}
