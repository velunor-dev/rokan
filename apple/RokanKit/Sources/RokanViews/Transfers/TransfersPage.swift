// Transfer page and shared queue controls. Apply filter edits to Rust's current filter so independent choices
// compose. Carry the rendered bulk action through activation. A progress update must never turn Pause into Resume
// or vice versa. Reserve room for retained columns and the full toolbar before dock collapse.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct TransfersPageModel {
    enum Empty: Equatable {
        case none, noTransfers, noMatch
    }

    typealias Bulk = TransferBulk
    static let parallelChoices = transferParallelChoices()
    static let rateChoices = transferRateChoices()

    let store: TransfersStore
    let status: PickStatus

    var empty: Empty {
        let snapshot = store.snapshot
        if snapshot.total == 0 { return .noTransfers }
        return snapshot.page.shownCount == 0 ? .noMatch : .none
    }

    var bulk: Bulk {
        let snapshot = store.snapshot
        return transferBulk(pausable: snapshot.pausable, paused: snapshot.paused)
    }

    func search(_ query: String) {
        change { $0.query = query }
    }

    func setScope(_ scope: TransferScope) {
        change { $0.scope = scope }
    }

    func toggleDirection(_ direction: TransferDirection) {
        change { $0.direction = $0.direction == direction ? nil : direction }
    }

    func setHost(_ connection: String) {
        change { $0.connection = $0.connection == connection ? nil : connection }
    }

    func performBulk(_ shown: Bulk) {
        guard shown.enabled else { return }
        if shown.resume { store.resumeAll() } else { store.pauseAll() }
    }

    func setParallel(_ files: UInt32) async {
        let pick = status.start()
        status.finish(pick, error: await store.setParallel(files).message)
    }

    func setRate(_ megabytes: UInt32) async {
        let pick = status.start()
        status.finish(pick, error: await store.setRate(megabytes).message)
    }

    func setConflict(_ policy: ConflictPolicy) async {
        let pick = status.start()
        status.finish(pick, error: await store.setConflict(policy).message)
    }

    private func change(_ edit: (inout TransferFilter) -> Void) {
        var filter = store.snapshot.filter
        edit(&filter)
        store.setFilter(filter)
    }
}

public struct TransfersPage: View {
    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.revealer) private var revealer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.displayScale) private var displayScale
    @State private var width: CGFloat = 0
    @State private var toolbarWidth: CGFloat = 0

    public init() {}

    public var body: some View {
        let theme = settings.theme
        let status = window.transfersStatus
        let model = TransfersPageModel(store: transfers, status: status)
        let actions = TransferActions(store: transfers, status: status, revealer: revealer, pasteboard: pasteboard)
        let record = TransferTable.record(.page, store: transfers, settings: settings, status: status)
        let columns = record.columns()
        let scale = CGFloat(theme.metrics.scale)
        let retained = Set(TableLayout.shown(columns, available: 0, scale: scale))
        let need = max(columns.filter { retained.contains($0.id) }.reduce(0) { $0 + $1.points(scale) }, toolbarWidth)
        let line = Rectangle().fill(theme.color(.separator)).frame(height: CGFloat(theme.metrics.separator) / displayScale)
        VStack(alignment: .leading, spacing: 0) {
            TransfersToolbar(model: model) { toolbarWidth = $0 }
            line
            Group {
                switch model.empty {
                case .none:
                    TransferTable(
                        store: transfers, list: .page, record: record, columns: columns, theme: theme, width: width, actions: actions
                    )
                    .choosesColumns { ColumnChooser(identifier: "transfers-columns-panel", record: record, close: $0) }
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                case .noTransfers:
                    EmptyPage("ui-transfers-empty", identifier: "transfers-empty")
                case .noMatch:
                    NoMatches(title: L("ui-transfers-no-match"), page: "transfers") {
                        transfers.setFilter(TransferFilter(query: "", scope: .all, direction: nil, connection: nil))
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: need, initial: true) { window.centerMin["transfers"] = need }
    }
}
