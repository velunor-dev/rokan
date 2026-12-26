import Foundation
import Observation
import os
import RokanCore
@testable import RokanKit
import Testing

@MainActor struct ProcessesStoreTests {
    private func live(_ rig: ProcessesRig, _ rows: [ProcessRow], revision: UInt64, sort: String = "cpu", filter: String = "") {
        rig.show(listing("c", .live, rows, revision: revision, sort: SortState(column: sort, ascending: false), filter: filter))
    }

    private func watched(_ ids: [String] = ["a", "b", "c"]) -> ProcessesRig {
        let rig = ProcessesRig()
        rig.store.claim(rig.owner, connection: "c")
        live(rig, ids.map { processRow($0, cpu: "1.0%") }, revision: 1)
        return rig
    }

    @Test func aNoticeAssignsOnlyAChangedSnapshot() {
        let rig = watched()
        let changes = OSAllocatedUnfairLock(initialState: 0)
        withObservationTracking {
            _ = rig.store.snapshot
            _ = rig.store.rows
        } onChange: {
            changes.withLock { $0 += 1 }
        }
        rig.notify()
        #expect(changes.withLock { $0 } == 0)
        live(rig, [processRow("a", cpu: "2.0%"), processRow("b"), processRow("c")], revision: 2)
        #expect(changes.withLock { $0 } == 1)
        #expect(rig.store.snapshot.revision == 2)
        #expect(rig.store.rows.first?.cpu == "2.0%")
    }

    @Test func aSameRevisionWithNewTextsIsAssigned() {
        let rig = watched()
        var translated = ProcessListing(header: rig.store.snapshot, rows: rig.store.allRows)
        translated.header.version += 1
        translated.header.blocks = [translated.header.version]
        translated.header.columns[0].title = "名称"
        translated.rows[0].state = "睡眠"
        rig.show(translated)
        #expect(rig.store.snapshot.revision == 1)
        #expect(rig.store.snapshot.columns[0].title == "名称")
        #expect(rig.store.rows.first?.state == "睡眠")
    }

    @Test func pagesRejectStaleRowsAndReuseUnchangedBlocks() {
        let rig = ProcessesRig()
        var value = listing("c", .live, (0...200).map { processRow(String($0)) })
        rig.show(value)
        rig.stub.script { $0.stale = true }
        #expect(rig.store.rows.first == nil)
        rig.stub.script { $0.stale = false }
        let previous = rig.store.rows
        #expect(previous.first?.id == "0")
        #expect(previous.row(at: 200)?.id == "200")
        rig.stub.forget()
        value.header.version = 2
        value.header.blocks[1] = 2
        value.rows[200].cpu = "5%"
        rig.show(value)
        #expect(rig.store.rows.first?.id == "0")
        #expect(rig.store.rows.row(at: 200)?.cpu == "5%")
        #expect(previous.row(at: 200)?.cpu == "")
        #expect(rig.stub.calls == ["state", "rows 200"])
    }

    @Test func aSignalFailureCarriesItsSentenceAndRefreshes() async {
        let rig = watched()
        rig.stub.script { $0.signals = [{ throw AppError.Failed(message: "denied") }] }
        rig.stub.forget()
        let result = await rig.store.signal("b", .kill)
        #expect(result == .failure(StoreError(message: "denied")))
        #expect(rig.stub.calls == ["signal b kill", "state"])
    }

    @Test func aSignalAnswerComesBackAndRefreshes() async {
        let rig = watched()
        rig.stub.script { $0.signals = [{ .stale }] }
        rig.stub.forget()
        #expect(await rig.store.signal("b", .end) == .success(.stale))
        #expect(rig.stub.calls == ["signal b end", "state"])
    }
}
