import RokanCore
import RokanKit
import SwiftUI

struct BenchResult: View {
    let name: String
    let record: BenchRecord
    let history: [BenchRecord]
    let compare: () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss

    struct Row {
        let label: String
        let current: String
        let previous: String?
        let delta: String?
        var help: String?
    }

    static func date(_ at: Int64) -> String { displayDate(seconds: at, style: .calendar) }

    static func time(_ at: Int64) -> String { displayDate(seconds: at, style: .collected) }

    private static func previous(_ record: BenchRecord, in history: [BenchRecord]) -> BenchRecord? {
        history.first { $0.id == record.previous && $0.connection == record.connection && $0.version == record.version }
    }

    static func previousTitle(_ previous: BenchRecord?) -> String {
        L("ui-bench-previous") + (previous.map { " " + date($0.at) } ?? "")
    }

    static func rows(_ record: BenchRecord, history: [BenchRecord]) -> [Row] {
        let previous = previous(record, in: history)
        var rows: [Row] = []
        for line in record.lines {
            let old = previous?.lines.first { $0.item == line.item }
            let missing = previous != nil && (line.item == .netDown || line.item == .netUp) ? MonitorDisplay.dash : nil
            rows.append(Row(label: line.label, current: line.skippedText ?? line.valueText,
                            previous: old?.skippedText ?? old?.valueText ?? missing, delta: old == nil ? nil : line.deltaText))
            if line.item == .cpuMulti, let ratio = record.multiplier {
                rows.append(Row(label: L("ui-bench-ratio"), current: ratio, previous: previous?.multiplier, delta: nil, help: L("ui-tip-bench-ratio")))
            }
        }
        return rows
    }

    var body: some View {
        let theme = settings.theme
        let version = L("ui-bench-version", ["version": String(record.version)])
        let previous = Self.previous(record, in: history)
        FormDialog(title: L("ui-bench-result", ["name": name]), subtitle: Self.time(record.at), close: { dismiss() }, width: .results) {
            Text([record.configuration, version].filter { !$0.isEmpty }.joined(separator: " · "))
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            VStack(spacing: 0) {
                BenchTableRow(label: L("ui-bench-item"), values: [L("ui-bench-current"), Self.previousTitle(previous), L("ui-bench-change")], header: true)
                ForEach(Self.rows(record, history: history), id: \.label) { row in
                    BenchTableRow(label: row.label, values: [row.current, row.previous ?? "", row.delta ?? ""], changes: true)
                        .rokanTooltip(row.help ?? "")
                }
            }
            if !record.latency.isEmpty {
                Text(L("ui-bench-latency"))
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    .accessibilityAddTraits(.isHeader)
                LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: theme.spacing(6)), count: 2), spacing: 0) {
                    ForEach(record.latency, id: \.regionText) { row in
                        KeyValueLine(title: row.regionText, value: row.msText, mono: true,
                                     color: row.msText == L("bench-latency-timeout") ? .textTertiary : .textSecondary,
                                     identifier: "bench-latency")
                            .accessibilityLabel("\(row.regionText) \(row.msText)")
                            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                    }
                }
            }
            if let other = history.first(where: { $0.version != record.version }) {
                Text(L("ui-bench-excluded", ["date": Self.date(other.at)]))
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            }
        } actions: {
            BenchCopy(records: [record.id]).accessibilityIdentifier("bench-result-copy")
            Spacer()
            Button(L("ui-bench-compare"), action: compare).buttonStyle(RokanButtonStyle(kind: .text))
            Button(L("ui-done")) { dismiss() }.buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
        }
    }
}

struct BenchCopy: View {
    let records: [Int64]
    @Environment(AppModel.self) private var app
    @Environment(\.pasteboard) private var pasteboard

    var body: some View {
        Button { app.bench.copy(records, to: pasteboard) } label: {
            Label(L("ui-bench-copy"), icon: .copy)
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .disabled(records.isEmpty)
    }
}

struct BenchTableRow: View {
    let label: String
    let values: [String]
    var header = false
    var changes = false
    @Environment(SettingsStore.self) private var settings

    private func color(_ index: Int, _ value: String) -> ThemeColorName {
        if header || (changes && index == 1) { return .textSecondary }
        if changes && index == 2 { return value.hasPrefix("-") ? .statusWarn : .statusOk }
        return .text
    }

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Text(label).foregroundStyle(theme.color(header ? .textSecondary : .text))
                .frame(width: theme.spacing(4) * 7, alignment: .leading)
            ForEach(values.indices, id: \.self) { index in
                Text(values[index])
                    .font(Font(theme.font(header ? .small : .mono)))
                    .foregroundStyle(theme.color(color(index, values[index])))
                    .multilineTextAlignment(.trailing)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .font(Font(theme.font(header ? .small : .body)))
        .padding(.horizontal, theme.spacing(1))
        .frame(minHeight: CGFloat(theme.metrics.h32))
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
        .accessibilityElement(children: .combine)
    }
}
