// Terminal transfer panel. Use the panel listing and column record independently of page filtering and sorting.
// Share queue actions and failure status with the page without taking terminal focus on mount.
import RokanCore
import RokanKit
import SwiftUI

struct TransfersPanel: View {
    enum Lead: Equatable {
        case summary(String), failure(String)
    }

    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.revealer) private var revealer
    @Environment(\.pasteboard) private var pasteboard
    @State private var width: CGFloat = 0

    static func lead(_ snapshot: TransferHeader, status: PickStatus) -> Lead {
        status.error.map(Lead.failure) ?? .summary(snapshot.summary)
    }

    var body: some View {
        let theme = settings.theme
        let status = window.transfersStatus
        let snapshot = transfers.snapshot
        let model = TransfersPageModel(store: transfers, status: status)
        let bulk = model.bulk
        let bulkID = bulk.resume ? "ui-transfers-resume-all" : "ui-transfers-pause-all"
        let record = TransferTable.record(.panel, store: transfers, settings: settings, status: status)
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(2)) {
                switch Self.lead(snapshot, status: status) {
                case .summary(let summary):
                    Text(summary)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .lineLimit(1)
                        .truncationMode(.tail)
                case .failure(let error):
                    ErrorText(text: error)
                        .lineLimit(1)
                        .truncationMode(.tail)
                        .rokanTooltip(error, when: .truncated)
                        .accessibilityIdentifier("transfers-panel-error")
                }
                Spacer(minLength: theme.spacing(2))
                IconButton(icon: bulk.resume ? .play : .pause, labelID: bulkID, identifier: "transfers-panel-bulk") {
                    model.performBulk(bulk)
                }
                .disabled(!bulk.enabled)
                .rokanTooltip(L(bulkID))
                IconButton(
                    icon: .checkCircle, labelID: "ui-transfers-clear-finished", identifier: "transfers-panel-clear-finished"
                ) {
                    transfers.clearFinished()
                }
                .disabled(snapshot.done == 0)
                .rokanTooltip(L("ui-transfers-clear-finished"))
            }
            .padding(.horizontal, theme.spacing(3))
            .padding(.vertical, theme.spacing(1))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("transfers-panel-header")
            Group {
                if snapshot.panel.shownCount == 0 {
                    EmptyPage("ui-transfers-empty", identifier: "transfers-panel-empty")
                } else {
                    let actions = TransferActions(store: transfers, status: status, revealer: revealer, pasteboard: pasteboard)
                    TransferTable(
                        store: transfers, list: .panel, record: record, columns: record.columns(), theme: theme, width: width,
                        actions: actions
                    )
                    .choosesColumns { ColumnChooser(identifier: "transfers-panel-columns-panel", record: record, close: $0) }
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}
