// Hosted tests of the route test sheet: which keys belong to a text field or a list and which end the test with the
// sheet. Two sheets that open without a focus show that Escape does not need one.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct RouteHostTests {
    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let delegate: AppDelegate
        let controller: MainWindowController
        let window: NSWindow

        static func make() async throws -> Scene {
            _ = Keeper.window
            let fixture = try await Fixture.make(Fixture.showcase)
            fixture.app.mockRoutes(scene: .home)
            let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let controller = try #require(delegate.windowController)
            let window = try #require(controller.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 960, height: 600))
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return Scene(fixture: fixture, delegate: delegate, controller: controller, window: window)
        }

        var waitView: NSView? { window.attachedSheet?.contentView ?? window.contentView }
        var route: RouteSnapshot? { fixture.app.route().snapshot() }

        func open() async throws -> NSWindow {
            try await until { window.attachedSheet == nil }
            controller.state.route = .host(connection: Fixture.Showcase.hosts[0])
            try await until { window.attachedSheet?.isKeyWindow == true || window.attachedSheet != nil && route != nil }
            let sheet = try #require(window.attachedSheet)
            _ = try await element("route-end", in: sheet)
            try await frames(2, in: sheet)
            return sheet
        }

        func left(sourceLocation: SourceLocation = #_sourceLocation) async throws {
            #expect(route == nil, "Closing the sheet ends the test", sourceLocation: sourceLocation)
            try await until({ window.attachedSheet == nil && controller.state.route == nil }, sourceLocation: sourceLocation)
        }
    }

    private func key(_ characters: String, _ code: UInt16, in window: NSWindow) {
        window.send(characters, keyCode: code, menu: false)
    }

    @Test func returnEntersTheAddressAndOnlyThenClosesTheSheet() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        var sheet = try await s.open()
        let scale = CGFloat(s.fixture.model.settings.theme.metrics.scale)
        #expect(sheet.frame.size == NSSize(width: 880 * scale, height: 600 - 48 * scale))
        let typing = {
            AX.press(try await s.element("route-end", in: sheet))
            AX.press(try await s.element("route-end-address", in: sheet))
            _ = try await s.element("route-address", in: sheet)
            try await s.until { sheet.firstResponder is NSTextView }
            try await s.frames(2, in: sheet)
            sheet.type("8888")
        }
        try await typing()
        key("\r", 36, in: sheet)
        try await s.until { s.route?.end == .address(text: "8888") }
        #expect(s.window.attachedSheet === sheet)

        try await typing()
        key("\u{1b}", 53, in: sheet)
        try await s.until { AX.find("route-address", in: sheet) == nil }
        #expect(s.route?.end == .address(text: "8888") && s.window.attachedSheet === sheet)

        try await s.frames(2, in: sheet)
        key("\r", 36, in: sheet)
        try await s.left()

        sheet = try await s.open()
        AX.press(try await s.element("route-end", in: sheet))
        _ = try await s.element("route-end-address", in: sheet)
        try await s.frames(2, in: sheet)
        key("\u{1b}", 53, in: sheet)
        try await s.until { AX.find("route-end-address", in: sheet) == nil }
        #expect(s.window.attachedSheet === sheet)
        try await s.frames(2, in: sheet)
        key("\u{1b}", 53, in: sheet)
        try await s.left()

        sheet = try await s.open()
        s.delegate.cleanUpWindow()
        try await s.left()

        sheet = try await s.open()
        s.controller.state.forgetInput()
        try await s.until { s.window.attachedSheet == nil }
    }

    @Test(arguments: ["bench", "sync"]) func escapeClosesASheetWhereNothingHasTheFocus(_ name: String) async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let state = s.controller.state
        if name == "bench" {
            let host = Fixture.Showcase.hosts[0]
            state.bench = BenchRequest(connection: host, name: "host", page: .confirm)
        } else {
            state.sheet = .syncInput
        }
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        try await s.frames(3, in: sheet)
        #expect(sheet.firstResponder === sheet)
        key("\u{1b}", 53, in: sheet)
        try await s.until { s.window.attachedSheet == nil }
    }
}
