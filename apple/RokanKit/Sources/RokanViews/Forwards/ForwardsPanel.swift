// Terminal forwards panel. Use the unfiltered listing for both rows and actions so a page filter cannot
// disable a visible control. Share the page's column record and leave focus in the terminal on mount.
import RokanCore
import RokanKit
import SwiftUI

struct ForwardsPanel: View {
    @Environment(ForwardsStore.self) private var forwards
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.urlOpener) private var opener
    @State private var width: CGFloat = 0

    var body: some View {
        let theme = settings.theme
        let model = ForwardsPageModel(forwards: forwards, window: window, confirmer: confirmer)
        let record = ColumnRecord(table: "forwards", defs: forwards.snapshot.columns, settings: settings, status: window.forwardsStatus)
        VStack(alignment: .leading, spacing: 0) {
            if forwards.snapshot.allRows.isEmpty {
                EmptyPage("ui-forwards-empty", identifier: "forwards-panel-empty")
            } else {
                ForwardTable(
                    store: forwards, record: record, columns: record.columns(), theme: theme, width: width, settings: settings,
                    window: window,
                    actions: ForwardActions(
                        store: forwards, window: window, status: window.forwardsStatus, confirmer: confirmer,
                        pasteboard: pasteboard, opener: opener,
                        listing: .all
                    ),
                    listing: .all
                )
                .choosesColumns { ColumnChooser(identifier: "forwards-panel-columns-panel", record: record, close: $0) }
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            }
            if let error = model.error {
                ErrorText(text: error)
                    .lineLimit(1)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
                    .accessibilityIdentifier("forwards-error")
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }
}
