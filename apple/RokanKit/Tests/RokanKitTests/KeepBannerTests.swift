// Keep banners follow the pane's host, independently of the monitor selection.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct KeepBannerTests {
    private static let reason = KeepNotice(text: "Session keeping unavailable: the Rokan agent is not installed on the host.", agent: true)

    private static func agent(_ state: MonitorAgentState, note: String = "", failed: Bool = false) -> MonitorAgent {
        MonitorAgent(
            state: state, text: "agent", detail: nil, note: note, failed: failed, others: 0
        )
    }

    @Test func theBannerShowsTheReasonAndCanBeDismissed() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let host = Fixture.Showcase.hosts[0]
        #expect(fixture.app.mockKeep(connection: host, on: true))
        #expect(fixture.app.mockKeeping(connection: host, mode: .noAgent))
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let id = store.connect(connection: host)
        let session = { store.snapshot.sessions.first { $0.id == id } }
        try await fixture.waitUntil { session()?.status == .connected && session()?.keepNotice != nil }
        let notice = try #require(session()?.keepNotice)
        #expect(notice == Self.reason)
        #expect(session()?.keeping == false)
        store.dismissKeepNotice(session: id)
        #expect(session()?.keepNotice == nil)
    }

    @Test func aPaneOnAFormerServerShowsNoLatencyOfTheNewOne() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let host = Fixture.Showcase.hosts[0]
        let old = stores.sessions.connect(connection: host)
        let latency = { stores.monitor.latency(session: $0, connection: host, in: stores.sessions) }
        try await fixture.waitUntil(seconds: 8) { latency(old)?.isEmpty == false }
        #expect(fixture.app.mockMoveHost(id: host, host: "new.example"))
        let new = stores.sessions.connect(connection: host)
        try await fixture.waitUntil(seconds: 8) { latency(new)?.isEmpty == false }
        #expect(latency(old) == nil)
    }

    @Test func forwardingRefusalAndKeepFailureAreBothVisible() async throws {
        let scene = try await TerminalPageTests.Scene.make()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 200), styleMask: [], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        AX.enable(true)
        defer {
            AX.enable(false)
            scene.fixture.close(window)
        }
        var session = try await scene.connectFirst()
        session.agentForwardingRefused = true
        let reason = L("session-keep-encoding")
        session.keepNotice = KeepNotice(text: reason, agent: false)
        let banner = VStack(spacing: 0) { KeepBanner(session: session, store: scene.store) }
            .environment(scene.fixture.model.settings)
            .environment(MonitorRig().store)
        window.contentView = NSHostingView(rootView: banner)
        try await scene.fixture.waitUntil(laying: window.contentView) { AX.texts(in: window).contains(reason) }
        #expect(AX.texts(in: window).contains("The server refused to forward the local ssh-agent."))
    }

    @Test func theBannerWrapsInANarrowPane() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        func size(_ view: some View, width: CGFloat) -> CGSize {
            NSHostingController(rootView: view.environment(settings)).sizeThatFits(in: CGSize(width: width, height: 10_000))
        }
        let content = keepBanner(notice: Self.reason, agent: Self.agent(.absent))
        let row = { KeepBanner.Row(content: content, id: "s", error: nil, install: {}, dismiss: {}) }
        let wide = size(row(), width: 2_000)
        let narrow = 240 * CGFloat(settings.theme.metrics.scale)
        let tight = size(row(), width: narrow)
        #expect(tight.width <= narrow)
        #expect(tight.height > wide.height * 1.5)
        let button = size(MonitorAgentRow.button(.install, identifier: "b") {}, width: 2_000)
        #expect(tight.width >= button.width)

        let refused = "The install request was refused because another request for this host is still running."
        let failed = { KeepBanner.Row(content: content, id: "s", error: refused, install: {}, dismiss: {}) }
        let wideFailed = size(failed(), width: 2_000)
        let tightFailed = size(failed(), width: narrow)
        #expect(tightFailed.width <= narrow)
        #expect(tightFailed.height > wideFailed.height * 1.5)
        #expect(tightFailed.width >= button.width)
        let ready = keepBanner(notice: Self.reason, agent: Self.agent(.running))
        let rows = [nil, refused].map { KeepBanner.Row(content: ready, id: "s", error: $0, install: {}, dismiss: {}) }
        #expect(size(rows[0], width: narrow) == size(rows[1], width: narrow))
    }
}
