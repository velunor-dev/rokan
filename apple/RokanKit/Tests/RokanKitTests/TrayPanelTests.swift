// Synthetic snapshots exercise states the mock backend cannot hold steady while AppKit lays out the panel.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct TrayPanelTests {
    private func render(
        sessions: [TraySession] = [], forwards: [TrayForward] = [], pending: [String: Bool] = [:],
        perform: @escaping @MainActor (TrayCommand) -> Void = { _ in }, check: (TestStatusHost) throws -> Void
    ) async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let host = TestStatusHost()
        defer { host.close() }
        var state = fixture.app.tray().state()
        state.sessions = sessions
        state.forwards = forwards
        let panel = TrayPanel(snapshot: state, password: true, ai: fixture.model.ai, theme: fixture.model.settings.theme, busy: false, pendingSwitches: pending,
                              address: { "address-\($0)" }, perform: perform)
        host.present(NSHostingView(rootView: panel.environment(fixture.model.settings)))
        try check(host)
    }

    @Test(arguments: [true, false]) func reversePendingForward(pending: Bool) async throws {
        var actions: [TrayForwardAction] = []
        let row = TrayForward(id: "a", name: "Proxy", state: .stopped, action: pending ? .start : .stop)
        try await render(forwards: [row], pending: ["a": pending], perform: {
            if case .forward(_, let action) = $0 { actions.append(action) }
        }) { host in
            try host.press("tray-forward-a")
            #expect(actions == [pending ? .stop : .start])
        }
    }

    @Test func forwardRowUsesAddressWhenNameIsEmpty() async throws {
        try await render(forwards: [TrayForward(id: "a", name: "", state: .stopped, action: .start)]) { host in
            #expect(host.element("tray-forward-a").map(AX.name) == "address-a")
        }
    }

    @Test func failedForwardShowsFailedAndOffSwitch() async throws {
        try await render(forwards: [TrayForward(id: "a", name: "Tunnel", state: .failed, action: .start)]) { host in
            #expect(host.texts.contains("Failed"))
            let toggle = try #require(host.element("tray-forward-a"))
            #expect(AX.name(toggle) == "Tunnel" && AX.value(toggle) == "0" && AX.enabled(toggle))
        }
    }

    @Test func sessionSubtitles() async throws {
        let cases: [(TrayDot, Bool, String)] = [
            (.connected, true, "New notification"), (.connecting, false, "Connecting"),
            (.reconnecting, false, "Reconnecting"), (.disconnected, false, "Disconnected"),
            (.failed, true, "Failed"), (.connected, false, "Connected")
        ]
        let rows = cases.enumerated().map { i, item in
            TraySession(id: String(i), name: "session \(i)", title: "shell \(i)", status: item.0, attention: item.1, local: false)
        }
        try await render(sessions: rows) { host in
            for (i, item) in cases.enumerated() {
                let button = try #require(host.element("tray-session-\(i)"))
                let label = AX.name(button)
                #expect(label.contains(rows[i].name) && label.contains("shell \(i)"))
                #expect(AX.value(button) == item.2)
            }
        }
    }

    @Test func sessionCountFollowsTheLabel() async throws {
        let rows = [
            TraySession(id: "a", name: "db", title: nil, status: .connected, attention: false, local: false),
            TraySession(id: "b", name: "cache", title: nil, status: .connecting, attention: false, local: false),
            TraySession(id: "c", name: "Local", title: nil, status: .connected, attention: false, local: true),
        ]
        try await render(sessions: rows) { host in
            #expect(host.texts.contains("Connected 1"))
            #expect(host.element("tray-session-c") != nil)
        }
    }
}
