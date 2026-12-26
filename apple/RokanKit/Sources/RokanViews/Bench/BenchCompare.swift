import RokanCore
import RokanKit
import SwiftUI

struct BenchCompare: View {
    let connection: String
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss
    @State private var selected: Set<String>?

    var body: some View {
        let theme = settings.theme
        let _ = hosts.snapshot.revision
        let shown = app.bench.compare(connection)
        let active = selected ?? Set(shown.hosts.filter(\.chosen).map(\.id))
        let chosen = shown.hosts.filter { $0.record != nil && active.contains($0.id) }
        let records = chosen.compactMap(\.record)
        let table = app.bench.table(records)
        let count = L("ui-bench-hosts", ["count": String(chosen.count)])
        FormDialog(title: L("ui-bench-comparison"), subtitle: count, close: { dismiss() }, width: .comparison) {
            HStack(alignment: .top, spacing: theme.spacing(5)) {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: theme.spacing(0)) {
                        ForEach(shown.hosts, id: \.id) { host in
                            let checked = host.record != nil && active.contains(host.id)
                            Toggle(isOn: Binding(get: { checked }, set: { enabled in
                                selected = enabled ? active.union([host.id]) : active.subtracting([host.id])
                            })) {
                                VStack(alignment: .leading, spacing: 0) {
                                    Text(host.name).lineLimit(1).truncationMode(.middle)
                                    Text(host.detail).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                                }
                                .frame(minHeight: CGFloat(theme.metrics.h44))
                            }
                            .toggleStyle(RokanCheckbox())
                            .disabled(host.record == nil)
                            .rokanTooltip(host.name, when: .truncated)
                        }
                    }
                    .overlayScrollers()
                }
                .frame(width: theme.spacing(4) * 10, height: theme.spacing(4) * 14)
                VStack(alignment: .leading, spacing: theme.spacing(2)) {
                    ScrollView([.horizontal, .vertical]) {
                        VStack(spacing: 0) {
                            BenchTableRow(label: L("ui-bench-item"), values: chosen.map(\.name), header: true)
                            ForEach(table, id: \.label) { row in
                                BenchTableRow(label: row.label, values: row.values)
                            }
                        }
                        .frame(width: theme.spacing(4) * CGFloat(max(30, 8 + 7 * chosen.count)))
                        .overlayScrollers()
                    }
                    .frame(height: CGFloat(theme.metrics.h32) * CGFloat(min(13, table.count + 1)))
                    ForEach(shown.notes, id: \.self) { Text($0) }
                }
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            }
        } actions: {
            BenchCopy(records: records).accessibilityIdentifier("bench-compare-copy")
            Spacer()
            Button(L("ui-done")) { dismiss() }.buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
        }
    }
}
