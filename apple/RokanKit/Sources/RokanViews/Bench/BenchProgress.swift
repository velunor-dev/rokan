// Only the active stage and its fraction are sent during a run. Scores arrive together at completion.
import RokanCore
import RokanKit
import SwiftUI

struct BenchProgress: View {
    let title: String
    let entry: BenchEntry
    let cancel: () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        let theme = settings.theme
        FormDialog(title: title, subtitle: L("ui-in-progress"), close: { dismiss() }, width: .benchmark) {
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(2), verticalSpacing: theme.spacing(2)) {
                ForEach(entry.phases, id: \.title) { phase in
                    let active = phase.active
                    GridRow {
                        Text(phase.title)
                            .foregroundStyle(theme.color(active || phase.fraction == 1 ? .text : .textTertiary))
                        Bar(fraction: Double(phase.fraction), color: active ? .chartBlue : .statusOk, height: theme.spacing(1))
                        Text(phase.status).font(Font(theme.font(.mono))).gridColumnAlignment(.trailing)
                            .foregroundStyle(theme.color(active ? .chartBlue : .textSecondary))
                    }
                    .accessibilityElement(children: .combine)
                    .accessibilityValue(Double(phase.fraction).formatted(.percent.locale(Labels.shared.locale).precision(.fractionLength(0))))
                }
            }
            .font(Font(theme.font(.body)))
            Text(entry.remaining)
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
        } actions: {
            Button(L("ui-bench-stop"), action: cancel)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("bench-stop")
        }
    }
}
