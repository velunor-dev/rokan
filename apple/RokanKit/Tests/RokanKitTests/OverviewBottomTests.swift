// Cover the fixed transfer column, narrow stacked layout and transfer descriptions.
import Foundation
import RokanCore
@testable import RokanViews
import Testing

@MainActor struct OverviewBottomTests {
    private func row(_ state: TransferState, direction: TransferDirection = .download, finished: Int64? = nil) -> TransferRow {
        TransferRow(
            id: "t", name: "backup.tar.gz", folder: false, direction: direction, connection: "c", host: "db-1", from: "/a", to: "/b",
            state: state, tone: .normal, status: "Paused", note: "", total: 100, moved: 68, rate: 0, started: nil, finished: finished,
            doneAt: "", size: "84 MB", percent: 68, speed: "2.4 MB/s", eta: "41 s left", rates: [], average: "",
            transferred: "", actions: []
        )
    }

    @Test func theTransfersGoUnderTheActivityBelowBothColumnBases() {
        let wide = OverviewBottom.split(CGSize(width: 1000.5, height: 200), scale: 1, line: 0.5, detail: 320)
        #expect(!wide.stacked)
        #expect(wide.activity == 680)
        #expect(wide.transfers == 320)
        #expect(OverviewBottom.split(CGSize(width: 620.5, height: 200), scale: 1, line: 0.5, detail: 320).transfers == 248)
        let narrow = OverviewBottom.split(CGSize(width: 620, height: 500.5), scale: 1, line: 0.5, detail: 320)
        #expect(narrow.stacked)
        #expect(narrow.activity == 300)
        #expect(narrow.transfers == 200)
        #expect(OverviewBottom.split(CGSize(width: 900, height: 200), scale: 1.5, line: 0.5, detail: 320).stacked)
        #expect(!OverviewBottom.split(CGSize(width: 931, height: 200), scale: 1.5, line: 0.5, detail: 320).stacked)
        #expect(OverviewBottom.split(CGSize(width: 100, height: 0), scale: 1, line: 0.5, detail: 320).transfers == 0)
    }

    @Test func rowsWordTheirProgressAndTheirEnd() {
        let transfer = row(.running)
        let display = TransfersColumn.transfer(transfer, meta: transfer.speed, detail: TransfersColumn.line(transfer))
        #expect(display.visibility == .always)
        #expect(display.help == "backup.tar.gz\nDownload from db-1 · 2.4 MB/s · 41 s left")
        #expect(TransfersColumn.line(row(.running)) == "Download from db-1 · 2.4 MB/s · 41 s left")
        #expect(TransfersColumn.line(row(.paused, direction: .upload)) == "Upload to db-1 · Paused")
        let at = Int64(Calendar.current.date(from: DateComponents(year: 2026, month: 12, day: 10, hour: 13, minute: 12))!.timeIntervalSince1970)
        #expect(TransfersColumn.end(row(.done, finished: at)) == "84 MB · 13:12")
        #expect(TransfersColumn.end(row(.failed, finished: at)) == "Paused")
    }

    @Test func aButtonHeldWhileTheRowsMoveUpActsOnNone() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let transfers = s.stores.transfers
        let place = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0])
        let files = try ["notes.txt", "backup.tar.gz"].map { try s.fixture.fileID(s.stores.files, named: $0) }
        #expect(await transfers.download(at: place, rows: files, to: FileManager.default.temporaryDirectory.path).message == nil)
        s.show(TransfersColumn { _ in }.environment(transfers))
        let ids = transfers.pages(nil).prefix(2).map(\.id)
        try await s.until { ids.count == 2 && ids.allSatisfy { s.element("popover-transfer-pause-\($0)") != nil } }
        let place0 = AX.frame(try #require(s.element("popover-transfer-pause-\(ids[0])")))
        let point = s.frame.convertPoint(fromScreen: NSPoint(x: place0.midX, y: place0.midY))
        try s.mouse(.leftMouseDown, at: point)
        transfers.remove(ids[0])
        s.turn()
        #expect(s.element("popover-transfer-pause-\(ids[1])").map(AX.frame) == place0)
        try s.mouse(.leftMouseUp, at: point)
        #expect(transfers.row(ids[1])?.state != .paused)
        try s.click(at: point)
        try await s.until { transfers.row(ids[1])?.state == .paused }
    }
}
