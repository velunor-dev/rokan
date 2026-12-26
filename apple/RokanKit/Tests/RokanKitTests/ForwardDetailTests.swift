import AppKit
import Foundation
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension ForwardScene {
    var actions: ForwardActions {
        ForwardActions(
            store: forwards, window: window, status: window.forwardsStatus, confirmer: confirmer, pasteboard: pasteboard, opener: opener
        )
    }
    func detail(_ id: String) throws -> ForwardDetailModel {
        ForwardDetailModel(row: try #require(row(id)), actions: actions)
    }
}

@MainActor @Suite(.serialized) struct ForwardDetailTests {
    private let ids = Fixture.Showcase.forwards

    @Test func detailShowsTheReasonOfAFailure() async throws {
        let s = try await ForwardScene()
        for id in [ids[0], ids[1], ids[2], ids[6]] {
            let detail = try s.detail(id)
            #expect(detail.details == s.forwards.details(id) && detail.details.open == nil)
            #expect(detail.chart == nil && !detail.canOpen && detail.canCopy == (id != ids[2]))
        }

        let id = ids[3]
        try await s.run(id)
        #expect(try s.detail(id).details.reason == nil, "Starting a stopped forward has no failure reason")
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .lost))
        try await s.fixture.waitUntil { s.row(id)?.state == .reconnecting }
        let reconnecting = try s.detail(id).details
        #expect(reconnecting.reason == s.row(id)?.detail && reconnecting.reason != s.row(id)?.status)
        #expect(reconnecting.lines.contains { $0.id == "since" })
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .gaveUp))
        try await s.fixture.waitUntil { s.row(id)?.state == .failed }
        let reason = try #require(try s.detail(id).details.reason)
        #expect(!reason.isEmpty && reason == s.row(id)?.status)
    }

    @Test(arguments: [1, 2]) func runningDetailTracksTraffic(open: Int) async throws {
        let s = try await ForwardScene()
        let id = ids[0]
        try await s.run(id)
        let running = try s.detail(id)
        #expect(running.canOpen && running.started != nil)
        var unsampled = try #require(s.row(id))
        unsampled.receivedRates = []
        unsampled.sentRates = []
        #expect(ForwardDetailModel(row: unsampled, actions: s.actions).chart == nil)
        if open == 2 {
            s.forwards.selection = id
            let detail = { s.page.detailRow.map { ForwardDetailModel(row: $0, actions: s.actions) } }
            let line = { (lineID: String) in detail()?.details.lines.first { $0.id == lineID }?.value }
            let before = line("traffic")
            #expect(detail()?.details.open == L("ui-forward-detail-open", ["n": "0"]))
            #expect(s.fixture.app.mockForwardStep(forward: id, step: .traffic(open: 2, total: 7, sent: 4096, received: 8192)))
            try await s.fixture.waitUntil(seconds: 5) { s.row(id)?.open == 2 }
            let row = try #require(s.row(id))
            #expect(line("traffic") == row.trafficText && line("traffic") != before)
            #expect(detail()?.details.open == L("ui-forward-detail-open", ["n": "2"]))
            #expect(detail()?.details.connections.map(\.client) == ["127.0.0.1:51001", "127.0.0.1:51000"])
            return
        }
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .traffic(open: 1, total: 1, sent: 512, received: 2048)))
        try await s.fixture.waitUntil(seconds: 5) { s.row(id)?.open == 1 && s.row(id)?.receivedRates.isEmpty == false }
        let row = try #require(s.row(id))
        let detail = try s.detail(id)
        let chart = try #require(detail.chart)
        let first = try #require(row.receivedRates.firstIndex { $0 != nil })
        #expect(chart.above.map(\.values) == [row.receivedRates.dropFirst(first).map { $0.map { Double($0) } }])
        #expect(chart.below.map(\.values) == [row.sentRates.dropFirst(first).map { $0.map { Double($0) } }])
        let received = try #require(row.receivedRates.last ?? nil)
        let sent = try #require(row.sentRates.last ?? nil)
        #expect(detail.download == rate(bytesPerSecond: received) && detail.upload == rate(bytesPerSecond: sent))
        #expect(detail.speed == row.speed && !detail.speed.isEmpty)
        await s.forwards.stop(id)
        try await s.fixture.waitUntil { s.row(id)?.state == .stopped }
        #expect(try s.detail(id).chart == nil)
    }

    @Test func detailEditAndDelete() async throws {
        let s = try await ForwardScene()
        let id = ids[1]
        let detail = try s.detail(id)
        detail.perform(.edit)
        #expect(s.forwards.editing?.id == id && s.forwards.editing?.origin == .page)
        s.forwards.cancelEdit()

        s.confirmer.answer = false
        detail.perform(.delete)
        try await s.fixture.waitUntil { s.confirmer.asked.count == 1 }
        #expect(s.confirmer.asked.map(\.identifier) == ["forward-delete"] && s.confirmer.asked.last?.message == detail.title)
        s.confirmer.answer = true
        detail.perform(.delete)
        try await s.fixture.waitUntil { s.row(id) == nil }
        #expect(s.confirmer.asked.count == 2 && s.window.forwardsStatus.error == nil)
    }

    @Test func detailCopiesAndOpens() async throws {
        let s = try await ForwardScene()
        let id = ids[0]
        try s.detail(ids[2]).perform(.copyAddress)
        #expect(s.pasteboard.copied.isEmpty)
        try s.detail(id).perform(.openInBrowser)
        #expect(s.opener.opened.isEmpty)
        let shown = try s.detail(id).details.address
        #expect(shown == s.forwards.url(id))
        try s.detail(id).perform(.copyAddress)
        #expect(s.pasteboard.copied == [shown])
        #expect(s.window.forwardCopied.id == nil, "only the button that was pressed may show a check mark")

        try await s.run(id)
        let url = try #require(s.forwards.url(id))
        try s.detail(id).perform(.openInBrowser)
        #expect(s.opener.opened.map(\.absoluteString) == [url] && s.window.forwardsStatus.error == nil)
    }

    @Test func detailSurvivesDockChangesAndShowsDeleteErrors() async throws {
        let s = try await ShellScene.make(page: .forwards)
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let page = ForwardsPageModel(forwards: s.stores.forwards, window: s.window, confirmer: AnsweringConfirmer(true))
        try await s.fixture.waitUntil { s.window.liveDocks["forwards"] == [.leading] }
        s.stores.forwards.selection = ids[0]
        try await s.fixture.waitUntil { s.window.liveDocks["forwards"] == [.leading, .trailing] && s.window.dockAuto["forwards"] == [] }

        await s.window.toggleDock(.trailing, page: .forwards, settings: s.settings)
        #expect(s.settings.layouts["forwards"]?.trailing.collapsed == true)

        #expect(page.detailRow?.id == ids[0])

        await s.window.toggleDock(.trailing, page: .forwards, settings: s.settings)
        #expect(s.settings.layouts["forwards"]?.trailing.collapsed == false && page.detailRow?.id == ids[0])
        let store = s.stores.forwards
        let id = ids[1]
        store.selection = id
        let dock = DockModel(page: "forwards", panels: s.panels(.forwards), settings: s.settings, window: s.window)
        await dock.move("forward-detail", to: .bottom)
        try await s.until { s.window.liveDocks["forwards"]?.contains(.bottom) == true }
        dock.toggleMaximized()
        try await s.until { AX.find("forward-detail-more", in: s.frame) != nil && s.window.maximized.contains("forwards") }
        let actions = ForwardActions(
            store: store, window: s.window, status: s.window.forwardsStatus, confirmer: AnsweringConfirmer(true),
            pasteboard: RecordingPasteboard(), opener: RecordingOpener()
        )
        s.fixture.app.mockFailNext(call: MockCall.deleteForward)
        #expect(actions.perform(.delete, id))
        try await s.until { s.window.forwardsStatus.error != nil }
        let message = try #require(s.window.forwardsStatus.error)
        try await s.until { AX.texts(in: s.frame).contains(message) }
        #expect(store.selection == id, "Failed deletion keeps the maximized detail selected")
        #expect(actions.perform(.delete, id))
        try await s.until { store.selection == nil && s.window.forwardsStatus.error == nil }
    }
}
