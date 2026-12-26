// Overview activity and transfers dock content. The terminal sidebar also uses TransferProgress.
import RokanCore
import RokanKit
import SwiftUI

struct OverviewBrief: View {
    @Environment(SessionsStore.self) private var sessions
    @Environment(ActivityStore.self) private var activity
    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let log = activity.snapshot
        let moving = transfers.snapshot
        let small = Font(theme.font(.small))
        let mono = Font.system(size: CGFloat(theme.metrics.caption), design: .monospaced)
        let count = log.entries.count(where: \.alert)
        let alerts = labelCount(id: "ui-activity-alerts-count", n: UInt32(count))
        let latest = log.latest.map { ActivityRow(entry: $0).text(sessions.snapshot.sessions) }
        let progress = moving.overviewSummary
        HStack(spacing: theme.spacing(2)) {
            if let entry = log.latest, let latest {
                let row = ActivityRow(entry: entry)
                Dot(style: row.dot)
                Text(row.time).font(mono).foregroundStyle(theme.color(.textTertiary)).fixedSize()
                Text(latest).rokanTooltip(latest, when: .truncated).foregroundStyle(theme.color(.text)).lineLimit(1).truncationMode(.tail)
            }
            Spacer(minLength: 0)
            if count > 0 {
                Text(alerts).font(small).foregroundStyle(theme.color(.textAlert)).fixedSize()
            }
            Rule(height: theme.spacing(3))
            Text(L("ui-nav-transfers")).font(Font(theme.font(.body)).weight(.semibold))
                .foregroundStyle(theme.color(.textEmphasis)).fixedSize()
            Text(progress).font(small).numeric().foregroundStyle(theme.color(.textTertiary))
                .lineLimit(1).rokanTooltip(progress, when: .truncated).layoutPriority(1)
        }
        .font(Font(theme.font(.body)))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(latest ?? "")
        .accessibilityValue(
            [alerts, "\(L("ui-nav-transfers")) \(progress)"].filter { !$0.isEmpty }.joined(separator: ", ")
        )
    }
}

struct OverviewBottom: View {
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @Environment(\.dockControls) private var dockControls
    @Environment(\.closedPanel) private var closed

    static func wholeRows(_ height: CGFloat, theme: Theme) -> CGFloat {
        let header = CGFloat(theme.metrics.h32)
        let row = CGFloat(theme.metrics.h28)
        return header + max(0, ((height - header) / row).rounded(.down)) * row
    }

    static func split(_ size: CGSize, scale: CGFloat, line: CGFloat, detail: CGFloat) -> (stacked: Bool, activity: CGFloat, transfers: CGFloat) {
        let stacked = size.width - line < (360 + 260) * scale
        let room = max((stacked ? size.height : size.width) - line, 0)
        let activity = stacked ? (room * 0.6).rounded() : room - min(detail, room * 0.4)
        return (stacked, activity, room - activity)
    }

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        GeometryReader { geometry in
            let split = Self.split(geometry.size, scale: CGFloat(theme.metrics.scale), line: line, detail: CGFloat(theme.metrics.detailWidth))
            let stacked = split.stacked
            let layout = stacked ? AnyLayout(VStackLayout(spacing: 0)) : AnyLayout(HStackLayout(spacing: 0))
            layout {
                ActivityPanel { !closed && window.visible && app.page == .overview }
                    .frame(width: stacked ? nil : split.activity, height: Self.wholeRows(stacked ? split.activity : geometry.size.height, theme: theme))
                    .environment(\.dockControls, stacked ? dockControls : nil)
                Rectangle().fill(theme.color(.separator)).frame(width: stacked ? nil : line, height: stacked ? line : nil)
                TransfersColumn()
                    .frame(width: stacked ? nil : split.transfers, height: Self.wholeRows(stacked ? split.transfers : geometry.size.height, theme: theme))
                    .environment(\.dockControls, stacked ? nil : dockControls)
            }
        }
    }
}

struct TransfersColumn: View {
    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls

    static func line(_ row: TransferRow) -> String {
        if row.state == .done, let finished = row.finished {
            return L("ui-transfer-done-at", ["size": row.size, "time": ActivityRow.clock(finished)])
        }
        let way = row.direction == .download
            ? L("ui-transfer-download-from", ["host": row.host]) : L("ui-transfer-upload-to", ["host": row.host])
        let parts = row.state == .running ? [way, row.speed, row.eta] : [way, row.status]
        return parts.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    static func transfer(_ row: TransferRow, meta: String, detail: String) -> ListRow {
        ListRow(symbol: row.direction == .download ? .arrowLineDown : .arrowLineUp,
                text: row.name, meta: meta, help: "\(row.name)\n\(detail)", visibility: .always)
    }

    static func end(_ row: TransferRow) -> String {
        guard row.state == .done, let finished = row.finished else { return row.status }
        return "\(row.size) · \(ActivityRow.clock(finished))"
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = transfers.snapshot
        let pages = transfers.pages(nil)
        PanelShell(
            title: L("ui-nav-transfers"), meta: labelCount(id: "ui-host-transfer-count", n: snapshot.running), embedded: true
        ) {
            IconButton(icon: .pause, labelID: "ui-transfers-pause-all", identifier: "overview-transfers-pause-all") {
                transfers.pauseAll()
            }
            .disabled(snapshot.pausable == 0)
            dockControls
        } content: {
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(0..<Int(snapshot.total), id: \.self) { index in
                        OverviewTransferRow(pages: pages, index: index, theme: theme)
                    }
                }
                .overlayScrollers()
            }
            .overlay { if snapshot.total == 0 { EmptyPage("ui-transfers-empty", identifier: "overview-transfers-empty") } }
        }
    }
}

private struct OverviewTransferRow: View {
    let pages: PagedRows<TransferRow>
    let index: Int
    let theme: Theme

    var body: some View {
        if let row = pages.row(at: index) {
            let running = row.state == .running
            let progress = [row.percent.map { "\($0)%" } ?? "", row.speed].filter { !$0.isEmpty }.joined(separator: " · ")
            let meta = running && !progress.isEmpty ? progress : TransfersColumn.end(row)
            let detail = TransfersColumn.line(row)
            TransfersColumn.transfer(row, meta: meta, detail: detail)
                .background {
                    if row.finished == nil, let percent = row.percent {
                        GeometryReader { geo in
                            theme.color(.chartBlue).opacity(0.08)
                                .frame(width: geo.size.width * CGFloat(percent) / 100)
                        }
                    }
                }
                .accessibilityValue(running ? [meta, detail].joined(separator: ", ") : detail)
                .accessibilityIdentifier("overview-transfer-\(row.id)")
        }
    }
}

struct TransferProgress: View {
    let row: TransferRow
    let line: String
    let identifier: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(2)) {
                Text(verbatim: row.name)
                    .foregroundStyle(theme.color(.text))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(verbatim: row.percent.map { "\($0)%" } ?? "")
                    .font(Font(theme.font(.mono)))
                    .foregroundStyle(theme.color(.textSecondary))
            }
            Bar(fraction: row.percent.map { Double($0) / 100 }, color: .text, height: theme.spacing(1) * 3 / 4)
            Text(verbatim: line)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textTertiary))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .font(Font(theme.font(.body)))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier(identifier)
    }
}
