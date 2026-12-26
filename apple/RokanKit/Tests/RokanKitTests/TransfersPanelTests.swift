// Tests the terminal transfers panel's filtering, errors and queue actions with mock downloads.
// Exercise header commands through the model. A single transfer slot makes the active attempt deterministic.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private struct Scene: HostedScene {
    let fixture: Fixture
    let stores: Stores
    let window: WindowState
    let hosting: NSView
    let frame: NSWindow

    static let local = FileManager.default.temporaryDirectory.appending(path: "rokan-transfers-panel-tests").path

    static func make() async throws -> Scene {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let window = WindowState()
        let panel = TransfersPanel().environment(fixture.model.settings).environment(window).environment(stores.transfers)
            .environment(\.revealer, RecordingRevealer()).environment(\.pasteboard, RecordingPasteboard())
        let hosting = NSHostingView(rootView: AnyView(panel))
        hosting.sizingOptions = []
        let frame = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1200, height: 300), styleMask: [.titled], backing: .buffered, defer: false
        )
        frame.isReleasedWhenClosed = false
        frame.contentView = hosting
        hosting.layoutSubtreeIfNeeded()
        return Scene(fixture: fixture, stores: stores, window: window, hosting: hosting, frame: frame)
    }

    func close() { fixture.close(frame) }

    var store: TransfersStore { stores.transfers }

    var table: TransferTableView? {
        Self.descendants(of: hosting).lazy.compactMap { $0 as? TransferTableView }.first
    }

    func displayed() -> [String] {
        guard let table, let coordinator = table.delegate as? TransferTable.Coordinator else { return [] }
        return (0..<table.numberOfRows).compactMap { coordinator.transfer(at: $0)?.id }
    }

    func download(host: Int) async throws {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[host])
        let rows = [try fixture.fileID(stores.files, named: "notes.txt")]
        #expect(await store.download(at: place, rows: rows, to: Self.local).message == nil)
    }

    private static func descendants(of view: NSView) -> [NSView] {
        view.subviews.flatMap { [$0] + descendants(of: $0) }
    }
}

@MainActor struct TransfersPanelTests {
    @Test func thePanelShowsEveryHostWhateverThePageFilters() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(s.table == nil)
        try await s.download(host: 0)
        let first = try #require(s.store.pages(nil).first)
        try await s.until { s.displayed() == [first.id] }
        #expect(s.table?.accessibilityIdentifier() == "transfers-panel-table")
        TransfersPageModel(store: s.store, status: s.window.transfersStatus).setHost(first.connection)
        try await s.download(host: 1)
        try #require(s.store.snapshot.total == 2)
        #expect(s.store.rows(.page).map(\.id) == [first.id])
        try await s.until { Set(s.displayed()) == Set(s.store.allRows.map(\.id)) }
        #expect(s.displayed() == s.store.rows(.panel).map(\.id))
    }

    @Test func theHeaderShowsTheLastFailure() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let status = s.window.transfersStatus
        let record = TransferTable.record(.panel, store: s.store, settings: s.fixture.model.settings, status: status)
        let column = try #require(s.store.snapshot.columns.first { $0.priority != 0 }).id
        #expect(TransfersPanel.lead(s.store.snapshot, status: status) == .summary(s.store.snapshot.summary))
        s.fixture.app.mockFailNext(call: MockCall.saveSettings)
        await record.setVisible(column, false)
        let failure = try #require(status.error)
        #expect(!failure.isEmpty)
        #expect(TransfersPanel.lead(s.store.snapshot, status: status) == .failure(failure))
        await record.reset()
        #expect(status.error == nil)
        #expect(TransfersPanel.lead(s.store.snapshot, status: status) == .summary(s.store.snapshot.summary))
    }

    @Test func theHeaderButtonsActOnTheQueue() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let model = TransfersPageModel(store: s.store, status: s.window.transfersStatus)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: false, enabled: false))
        #expect(await s.store.setParallel(1).message == nil)
        try await s.download(host: 0)
        try await s.download(host: 1)
        try await s.fixture.waitUntil { s.fixture.app.mockTransfers() == 1 }
        #expect(s.store.snapshot.done == 0)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.fixture.waitUntil { s.store.snapshot.done == 1 }
        let finished = try #require(s.store.allRows.first { $0.state == .done }).id
        let other = try #require(s.store.allRows.first { $0.id != finished }).id

        #expect(model.bulk == TransfersPageModel.Bulk(resume: false, enabled: true))
        model.performBulk(model.bulk)
        #expect(s.store.snapshot.paused == 1)
        #expect(s.store.row(other)?.state == .paused)
        #expect(model.bulk == TransfersPageModel.Bulk(resume: true, enabled: true))

        s.store.clearFinished()
        #expect(s.store.snapshot.done == 0)
        #expect(s.store.allRows.map(\.id) == [other])
        try await s.until { s.displayed() == [other] }
    }
}
