// Hosted tests of session keeping and launch restoration. The mock models kept sessions without a server.
// Build stores in Fixture.prepare so they observe the startup transition that triggers restoration.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct KeepHostTests {
    @MainActor private struct Scene: HostScene {
        let fixture: Fixture
        let stores: Stores
        let delegate: AppDelegate
        let window: NSWindow

        static let host = Fixture.Showcase.hosts[0]

        static func make(settings: String? = nil, prepare: (RokanCore.App) -> Void = { _ in }) async throws -> Scene {
            _ = Keeper.window
            var built: Stores?
            let fixture = try await Fixture.make(Fixture.showcase, settings: settings, prepare: {
                built = Stores(app: $0.app, model: $0.model, bridge: $0.bridge)
            })
            let stores = try #require(built)
            #expect(fixture.app.mockKeep(connection: host, on: true))
            prepare(fixture.app)
            let delegate = AppDelegate()
            delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
            let window = try #require(delegate.windowController?.window)
            AX.enable(true)
            window.setContentSize(NSSize(width: 1500, height: 800))
            let scene = Scene(fixture: fixture, stores: stores, delegate: delegate, window: window)
            try await scene.until { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return scene
        }

        var sessions: [SessionView] { stores.sessions.snapshot.sessions }

        func session(_ id: String) -> SessionView? { sessions.first { $0.id == id } }

        func connect() async throws -> String {
            let id = stores.sessions.connect(connection: Self.host)
            fixture.model.page = .terminal
            try await until { session(id)?.status == .connected }
            return id
        }

        var waitView: NSView? { window.contentView }
    }

    @Test func connectingReattachesEveryKeptSession() async throws {
        let s = try await Scene.make { #expect($0.mockKept(connection: Scene.host, count: 3)) }
        defer { s.close() }
        let first = try await s.connect()
        try await s.until { s.stores.sessions.snapshot.tabs.count == 3 && s.sessions.allSatisfy { $0.status == .connected } }
        let kept = s.sessions.filter(\.keeping).count
        #expect(kept == 3)
        #expect(s.stores.sessions.focusedSession?.id == first)
        _ = try await s.element("toolbar-more")
        #expect(s.value("toolbar-more")?.contains("· On") == true)
        AX.press(try await s.element("toolbar-more"))
        _ = try await s.element("toolbar-end-session")
        #expect(s.calls(MockCall.endKept) == 0)
    }

    @Test func closingATabKeepsItsSessionAndConnectingBringsItBack() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let first = try await s.connect()
        #expect(s.session(first)?.keeping == true)
        let tab = try #require(s.stores.sessions.activeTab)
        s.stores.sessions.closeTab(tab: tab.id)
        try await s.until { s.sessions.isEmpty }
        let again = try await s.connect()
        try await s.until { s.session(again)?.keeping == true }
        #expect(s.stores.sessions.snapshot.tabs.count == 1)
        #expect(s.calls(MockCall.endKept) == 0)
        let opens = s.fixture.app.mockKeptOpens()
        #expect(opens.count == 2)
        let opened = try #require(opens.first)
        #expect(!opened.attach)
        #expect(opens.last == MockKeptOpen(name: opened.name, attach: true))
        try await s.until { s.value("toolbar-more")?.contains("· On") == true }
    }

    @Test func endSessionEndsAndClosesTheTab() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let id = try await s.connect()
        try await s.until { s.session(id)?.keeping == true }
        AX.press(try await s.element("toolbar-more"))
        AX.press(try await s.element("toolbar-end-session"))
        try await s.until { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        try await s.until { AX.find("session-end-confirm", in: sheet) != nil }
        let texts = AX.texts(in: sheet).joined(separator: "\n")
        #expect(texts.contains("End this session?"))
        #expect(texts.contains(s.stores.hosts.address(id: Scene.host)))
        let confirm = try #require(AX.find("session-end-confirm", in: sheet))
        #expect(AX.name(confirm) == "End Session")
        AX.press(confirm)
        try await s.until { s.window.attachedSheet == nil && s.session(id) == nil }
        #expect(s.calls(MockCall.endKept) == 1)
        #expect(s.stores.sessions.snapshot.tabs.isEmpty)
    }

    @Test func aServerWithoutTheAgentSaysSoAndOffersInstall() async throws {
        let s = try await Scene.make {
            #expect($0.mockKeeping(connection: Scene.host, mode: .noAgent))
            #expect($0.mockMonitor(connection: Scene.host, mode: .demo))
            #expect($0.mockAgent(connection: Scene.host, mode: .absent))
        }
        defer { s.close() }
        let id = try await s.connect()
        _ = try await s.element("keep-banner-\(id)")
        #expect(s.value("keep-banner-text-\(id)") == "Session keeping unavailable: the Rokan agent is not installed on the host.")
        _ = try await s.element("keep-install-\(id)", seconds: 8)
        #expect(s.session(id)?.keeping == false)
        AX.press(try await s.element("keep-dismiss-\(id)"))
        try await s.until { AX.find("keep-banner-\(id)", in: s.window) == nil }
        #expect(s.session(id)?.keepNotice == nil)
    }

    @Test func launchRestoresTheLastConnections() async throws {
        let hosts = Array(Fixture.Showcase.hosts.prefix(2))
        let last = hosts.map { "\"\($0)\"" }.joined(separator: ",")
        let settings = #"{"format":1,"welcome_done":true,"restore_connections":true,"last_connections":[\#(last)]}"#
        let s = try await Scene.make(settings: settings)
        defer { s.close() }
        try await s.until { s.fixture.model.restores == 1 }
        #expect(s.fixture.model.page == .terminal)
        #expect(s.stores.sessions.snapshot.tabs.count == 2)
        let connections = s.sessions.compactMap { if case .ssh(let connection, _) = $0.target { connection } else { nil } }
        #expect(connections == hosts)
        _ = try await s.element("toolbar-duplicate")
    }
}
