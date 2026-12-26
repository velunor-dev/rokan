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
}
