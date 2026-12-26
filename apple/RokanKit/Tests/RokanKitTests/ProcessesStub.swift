// Shared process store fixture with scripted replies and manual Bridge notifications.
// Keep processColumns aligned with COLUMNS in crates/app/src/processes.rs. See Fixture.swift for ScriptedStub.
import Foundation
import RokanCore
@testable import RokanKit
import Testing

struct ProcessListing {
    var header: ProcessesSnapshot
    var rows: [ProcessRow]
}

struct ProcessesAnswers {
    var panels = StubPanels()
    var selection: String?
    var watches: [String] = []
    var stale = false

    mutating func edit(_ update: (inout StubPanels) -> Void) {
        let before = panels.target
        update(&panels)
        if before != panels.target {
            watches.append(panels.target.map { "watch " + $0 } ?? "unwatch")
            selection = nil
        }
    }

    var state = listing(nil, .idle, [], revision: 0)
    var menu: [ProcessAction] = []
    var confirmation: ProcessConfirmation?
    var signals: [@Sendable () async throws -> ProcessSignalled] = [{ .sent }]
    var sorts: [@Sendable () async throws -> Void] = [{}]
}

final class StubProcesses: ScriptedStub<ProcessesAnswers>, ProcessesProtocol, @unchecked Sendable {
    init() {
        super.init(ProcessesAnswers())
    }

    var watches: [String] { record("watches") { $0.watches } }

    func state() -> ProcessesSnapshot {
        record("state") { answers in
            var header = answers.state.header
            header.selection = answers.selection
            header.selectedIndex = answers.state.rows.firstIndex { $0.id == answers.selection }.map(UInt32.init)
            return header
        }
    }

    func rows(offset: UInt32, limit: UInt32) -> ProcessPage {
        record("rows \(offset)") {
            ProcessPage(version: $0.state.header.version + ($0.stale ? 1 : 0),
                        rows: Array($0.state.rows.dropFirst(Int(offset)).prefix(Int(limit))))
        }
    }

    func claim(owner: String, connection: String?) { script { $0.edit { $0.mount(owner, connection) } } }
    func follow(owner: String, connection: String?) { script { $0.edit { $0.change(owner, connection) } } }
    func release(owner: String) { script { $0.edit { $0.remove(owner) } } }
    func owns(owner: String) -> Bool { record("owns") { $0.panels.owns(owner) } }
    func contains(id: String) -> Bool { record("contains") { $0.state.rows.contains { $0.id == id } } }
    func select(id: String?) { script { $0.selection = id } }

    func setSort(column: String, ascending: Bool) async throws {
        try await record("setSort \(column) \(ascending)") { Self.next(&$0.sorts) }()
    }

    func setFilter(text: String) { record("setFilter \(text)") { _ in } }

    func menu(id: String) -> [ProcessAction] { record("menu \(id)") { $0.menu } }

    func confirmation(id: String, action: ProcessAction) -> ProcessConfirmation? {
        record("confirmation \(id) \(action)") { $0.confirmation }
    }

    func signal(id: String, action: ProcessAction) async throws -> ProcessSignalled {
        try await record("signal \(id) \(action)") { Self.next(&$0.signals) }()
    }
}

@MainActor final class ProcessesRig {
    let stub = StubProcesses()
    let store: ProcessesStore
    let owner = UUID().uuidString
    private let notifications = ManualBridge()

    init() {
        store = ProcessesStore(processes: stub, bridge: notifications.bridge)
        stub.forget()
    }

    func notify() {
        notifications.notify(.processes)
    }

    func show(_ snapshot: ProcessListing) {
        stub.script { $0.state = snapshot }
        notify()
    }

    func until(at: SourceLocation = #_sourceLocation, _ condition: @MainActor () -> Bool) async throws {
        try await Fixture.waitUntil(at: at, condition)
    }
}

let processColumns: [ColumnDef] = [
    ("name", "Name", 160, 100, 0, true, true), ("pid", "PID", 64, 48, 3, true, true), ("user", "User", 90, 60, 2, true, true),
    ("cpu", "CPU", 64, 52, 4, true, true), ("memory", "Memory", 80, 60, 4, true, true),
    ("threads", "Threads", 64, 48, 1, false, true), ("state", "State", 80, 60, 1, false, true),
    ("command", "Command", 320, 120, 1, true, false),
].map { ColumnDef(id: $0, title: $1, defaultWidth: $2, minWidth: $3, priority: $4, defaultVisible: $5, sortable: $6) }

func listing(
    _ connection: String?, _ status: ProcessesStatus, _ rows: [ProcessRow], revision: UInt64 = 1, note: String = "",
    sort: SortState = SortState(column: "cpu", ascending: false), filter: String = "", columns: [ColumnDef] = processColumns
) -> ProcessListing {
    let count = UInt32(rows.count)
    let header = ProcessesSnapshot(
        connection: connection, status: status, note: note, revision: revision, total: count, shown: count, version: revision,
        orderVersion: revision, blockSize: 200, blocks: Array(repeating: revision, count: (rows.count + 199) / 200),
        selection: nil, selectedIndex: nil, columns: columns, sort: sort, filter: filter
    )
    return ProcessListing(header: header, rows: rows)
}

func processRow(_ id: String, cpu: String = "", pid: UInt32 = 100, name: String? = nil, command: String = "") -> ProcessRow {
    ProcessRow(
        id: id, pid: pid, name: name ?? id, user: "app", cpu: cpu, memory: "1.0 MiB",
        cpuPermille: nil, memoryPermille: nil, cpuLevel: .normal, memoryLevel: .normal, threads: "1", state: "Sleeping", command: command
    )
}
