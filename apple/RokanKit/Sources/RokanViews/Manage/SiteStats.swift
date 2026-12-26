// The agent supplies host-local date and hour labels. Error timestamps are
// absolute and use the same local clock as other management event lists.
import RokanCore
import RokanKit
import SwiftUI

private extension StatsRange {
    var key: String {
        switch self {
        case .today: "ui-stats-today"
        case .yesterday: "ui-stats-yesterday"
        case .last7: "ui-stats-last7"
        case .last30: "ui-stats-last30"
        }
    }
}

private extension SiteStatistics.Detail {
    var key: String {
        switch self {
        case .paths: "ui-stats-paths"
        case .referrers: "ui-stats-referrers"
        case .ips: "ui-stats-visitor-ips"
        case .countries: "ui-stats-countries"
        case .clients: "ui-stats-clients"
        case .statuses: "ui-stats-statuses"
        case .errors: "ui-stats-errors"
        case .slow: "ui-stats-slow"
        }
    }
}

private func fraction(_ count: UInt64, of total: UInt64) -> Double {
    total == 0 ? 0 : Double(count) / Double(total)
}

private extension StatsMetric {
    @MainActor var help: String {
        switch self {
        case .pv: L("ui-tip-stat-pv")
        case .uv: L("ui-tip-stat-uv")
        case .ips: L("ui-tip-stat-ips")
        default: ""
        }
    }
}

struct SiteStatsPage: View {
    @State private var rangeStatus = PickStatus()
    @State private var detailStatus = PickStatus()
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }
    private var stats: SiteStatistics { store.stats }

    var body: some View {
        ManageToolbar {} actions: {
            filters
            RokanMenu {
                MenuEntry(title: L("ui-stats-settings"), icon: .gear) {
                    Task { await store.openStatsSettings() }
                }
            } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more")) }
                .fixedSize()
        }
        if let failure = stats.failure, let title = stats.message {
            empty(title, failure.detail ?? failure.message, .warning)
        } else if let row = stats.row, row.name == nil, let title = stats.message {
            empty(title, L("ui-stats-manual-note"), .globe)
        } else if case .absent = store.sites?.state {
            empty(L("ui-site-absent"), L("ui-stats-no-sites-note"), .globe)
        } else if store.sites?.sites.contains(where: { $0.name != nil }) != true {
            ContentUnavailableView {
                theme.emptyStateLabel(L("ui-stats-no-sites"), icon: .globe)
            } description: {
                Text(L("ui-stats-no-sites-note")).frame(minWidth: CGFloat(theme.metrics.detailMax))
            } actions: {
                if store.canEditSites {
                    Button(action: store.newSite) { Label(L("manage-site-create"), icon: .plus) }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                }
            }
        } else if let report = stats.report {
            if stats.disabled {
                PanelBanner(title: L("ui-stats-disabled"), detail: report.totals.requests > 0 ? L("ui-stats-disabled-note") : nil,
                            buttons: [BannerButton(title: L("ui-issue-site-edit")) { Task { await store.editStatsSite() } }])
                    .disabled(!store.canEditSites)
            }
            if report.dropped > 0 {
                PanelBanner(title: L("ui-stats-dropped", ["count": report.dropped.formatted(.number.locale(Labels.shared.locale))]))
            }
            if report.totals.requests == 0, let title = stats.message {
                empty(title, stats.disabled ? nil : L("ui-stats-empty-note"), .listBullets)
            } else {
                dashboard(report)
            }
        } else {
            Spinner().fixedSize().frame(maxWidth: .infinity, maxHeight: .infinity)
        }
    }

    private func empty(_ title: String, _ note: String?, _ symbol: Icon) -> some View {
        ContentUnavailableView {
            theme.emptyStateLabel(title, icon: symbol)
        } description: {
            if let note {
                Text(verbatim: note).textSelection(.enabled).frame(minWidth: CGFloat(theme.metrics.detailMax))
            }
        }
    }

    private var filters: some View {
        let rows = store.sites?.sites ?? []
        let choices = [Choice(value: "", title: L("ui-stats-all-sites"), identifier: "stats-all")]
            + rows.map {
                let id = siteRowId(site: $0)
                return Choice(value: id, title: siteDomain(site: $0), identifier: "stats-" + id)
            }
        let ranges: [StatsRange] = [.today, .yesterday, .last7, .last30]
        return HStack(spacing: theme.spacing(2)) {
            ViewThatFits(in: .horizontal) {
                SegControl(labelID: "ui-panel-filter", choices: ranges.map { Choice(value: $0, title: L($0.key), identifier: $0.key) },
                           selected: rangeStatus.value(stats.range), size: .compact) { range in
                    rangeStatus.run(pending: range) { await store.showStats(for: stats.row, range: range) }
                }.fixedSize()
                Dropdown(titleID: "ui-panel-filter", identifier: "stats-range",
                         choices: ranges.map { Choice(value: $0.key, title: L($0.key), identifier: $0.key) }, selected: rangeStatus.value(stats.range).key) { key in
                    if let range = ranges.first(where: { $0.key == key }) {
                        rangeStatus.run(pending: range) { await store.showStats(for: stats.row, range: range) }
                    }
                }
            }
            Dropdown(titleID: "ui-site-tab-sites", identifier: "stats-site", choices: choices,
                     selected: stats.row.map(siteRowId) ?? "", fills: true) { id in
                let row = rows.first { siteRowId(site: $0) == id }
                Task { await store.showStats(for: row, range: stats.range) }
            }.frame(maxWidth: CGFloat(theme.metrics.h56 * 3))
        }
    }

    private func dashboard(_ report: SiteStats) -> some View {
        let from = String(report.from.suffix(5))
        let dates = report.hourly ? from : L("ui-stats-dates", ["from": from, "to": String(report.to.suffix(5))])
        let interval = L(report.hourly ? "ui-stats-hourly" : "ui-stats-daily")
        let note = stats.detail == .errors ? L("ui-stats-recent") : L("ui-stats-host") + (report.hourly ? " · " + interval : "")
        let metrics = statsMetrics(totals: report.totals, series: report.series)
        return GeometryReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    Text(dates + " · " + note)
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .padding(.vertical, theme.spacing(1)).padding(.horizontal, theme.spacing(3))
                    summary(metrics, narrow: proxy.size.width < CGFloat(theme.metrics.h56 * 12))
                    if stats.detail != .errors, let metric = metrics.first(where: { $0.metric == stats.metric }) {
                        trend(metric, report, interval: interval, width: proxy.size.width)
                    }
                    tabs
                    StatsDetails(report: report, stats: stats).id(stats.detail)
                }.frame(minHeight: proxy.size.height, alignment: .top)
            }
        }
    }

    private func summary(_ metrics: [StatsMetricView], narrow: Bool) -> some View {
        let line = CGFloat(theme.metrics.separator)
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        return LazyVGrid(columns: Array(repeating: GridItem(.flexible(), spacing: line), count: narrow ? 3 : 6), spacing: line) {
            ForEach(metrics, id: \.metric) { row in
                let selected = row.metric == stats.metric
                Button {
                    stats.metric = row.metric
                    if stats.detail == .errors { Task { await store.showStatsDetail(.paths) } }
                } label: {
                    VStack(alignment: .leading, spacing: theme.spacing(0)) {
                        Text(row.title).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                        Text(row.total).font(Font(theme.font(.dialogTitle))).numeric()
                            .foregroundStyle(theme.color(.textEmphasis)).minimumScaleFactor(0.7)
                    }.lineLimit(1).padding(.horizontal, theme.spacing(2))
                        .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h32 * 2), alignment: .leading).rokanTooltip(row.metric.help)
                        .background(theme.color(.panel))
                        .overlay(alignment: .bottom) {
                            if selected { theme.color(.textEmphasis).frame(height: CGFloat(theme.metrics.accentLine)) }
                        }
                }.buttonStyle(.plain).accessibilityAddTraits(selected ? .isSelected : [])
            }
        }.background(theme.color(.hairline)).clipShape(shape)
            .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: line))
            .padding(.horizontal, theme.spacing(3))
    }

    private func trend(_ row: StatsMetricView, _ report: SiteStats, interval: String, width: CGFloat) -> some View {
        let labels = report.series.map { String($0.label.suffix(5)) }
        let steps = max(1, min(labels.count - 1, Int(width / CGFloat(theme.metrics.h56))))
        return VStack(alignment: .leading, spacing: theme.spacing(0)) {
            HStack {
                Text(row.title).font(Font(theme.font(.body, weight: .semibold))).rokanTooltip(row.metric.help)
                Text(L(stats.range.key) + " · " + interval)
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            }
            SmoothAreaChart(samples: ChartSamples(row.values.map { $0 / row.ceiling }), ticks: row.ticks,
                            label: row.title, value: row.total)
            if labels.count > 1 {
                HStack(spacing: 0) {
                    ForEach(0...steps, id: \.self) { i in
                        if i != 0 { Spacer(minLength: 0) }
                        Text(labels[i * (labels.count - 1) / steps])
                    }
                }.font(Font(theme.font(.small))).numeric().foregroundStyle(theme.color(.textTertiary))
            }
        }.padding(.top, theme.spacing(2)).padding(.horizontal, theme.spacing(3))
    }

    private var tabs: some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal) {
                NavTabs(panel: true, choices: SiteStatistics.Detail.allCases.map {
                    Choice(value: $0, title: L($0.key), identifier: $0.key, help: $0 == .slow ? L("ui-tip-stat-slow") : nil)
                }, selected: detailStatus.value(stats.detail)) { detail in
                    detailStatus.run(pending: detail) { await store.showStatsDetail(detail) }
                }.padding(.horizontal, theme.spacing(3))
            }.scrollIndicators(.hidden)
                .onChange(of: stats.detail) { _, tab in proxy.scrollTo(tab) }
        }.padding(.top, theme.spacing(1))
            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
    }
}

struct StatsDetails: View {
    let report: SiteStats
    let stats: SiteStatistics
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        switch stats.detail {
        case .paths: table(report.paths, bytes: true, mono: true)
        case .referrers: table(report.referrers, mono: true)
        case .ips: table(report.ips, bytes: true, mono: true)
        case .countries: countries
        case .clients:
            section(L("ui-stats-client"))
            table(report.clients)
            section(L("ui-stats-spider"))
            table(report.spiders, warning: true)
        case .statuses: table(report.statuses, share: true)
        case .errors: errors
        case .slow:
            header(L("ui-stats-count"), L("ui-stats-average"))
            if report.slow.isEmpty { noRows }
            let top = report.slow.map(\.count).max() ?? 0
            ForEach(report.slow, id: \.path) { row in
                line(row.path, count: row.count, top: top, extra: L("ui-stats-duration", ["time": row.avgMs.formatted(.number.locale(Labels.shared.locale))]),
                     mono: true, warning: true)
            }
        }
    }

    private func section(_ title: String) -> some View {
        Text(title).font(Font(theme.font(.body, weight: .semibold)))
            .padding(.horizontal, theme.spacing(3)).padding(.top, theme.spacing(2))
    }

    private var noRows: some View {
        Text(L("ui-stats-no-rows")).foregroundStyle(theme.color(.textTertiary))
            .frame(maxWidth: .infinity).padding(theme.spacing(3))
    }

    private var column: CGFloat { CGFloat(theme.metrics.h44 * 2) }

    private func header(_ first: String, _ second: String = "") -> some View {
        HStack(spacing: theme.spacing(1)) {
            Spacer()
            Text(first).frame(width: column, alignment: .trailing)
            Text(second).frame(width: column, alignment: .trailing)
        }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .padding(.horizontal, theme.spacing(3)).padding(.top, theme.spacing(1)).padding(.bottom, theme.spacing(0))
    }

    private func line(_ title: String, count: UInt64, top: UInt64, extra: String, mono: Bool = false,
                      muted: Bool = false, warning: Bool = false) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Text(verbatim: title).font(Font(theme.font(mono ? .mono : .body)))
                .foregroundStyle(theme.color(muted ? .textTertiary : .text))
                .truncationMode(.middle).rokanTooltip(title, when: .truncated)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(count.formatted(.number.locale(Labels.shared.locale))).frame(width: column, alignment: .trailing)
            Text(extra).frame(width: column, alignment: .trailing)
        }.numeric().lineLimit(1).foregroundStyle(theme.color(.textSecondary))
            .frame(height: CGFloat(theme.metrics.h24))
            .background {
                GeometryReader { size in
                    RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusBar))
                        .fill(theme.color(warning ? .statusWarn : .chartBlue).opacity(0.1))
                        .frame(width: max(0, size.size.width - column * 2) * fraction(count, of: top))
                }
            }
            .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(0) / 2)
            .accessibilityElement(children: .combine)
    }

    @ViewBuilder private func table(_ rows: [StatsRow], bytes: Bool = false, share: Bool = false, mono: Bool = false, warning: Bool = false) -> some View {
        header(L("ui-stats-requests"), bytes ? L("ui-stats-bytes") : share ? L("ui-stats-share") : "")
        if rows.isEmpty { noRows }
        let top = rows.map(\.count).max() ?? 0
        ForEach(rows, id: \.key) { row in
            let title = switch row.key {
            case .direct: L("ui-stats-direct")
            case .other: L("ui-stats-other")
            case .value(let text): text
            }
            let extra = bytes ? fileBytes(n: row.bytes) : share ? statsShare(part: row.count, total: report.totals.requests) : "—"
            line(title, count: row.count, top: top, extra: extra, mono: mono && row.key != .direct && row.key != .other,
                 muted: row.key == .other, warning: warning)
        }
    }

    @ViewBuilder private var countries: some View {
        switch report.geo {
        case .pending: PanelBanner(title: L("ui-stats-geo-pending"))
        case .failed: PanelBanner(title: L("ui-stats-geo-failed"), alert: true)
        case .ready: EmptyView()
        }
        header(L("ui-stats-uv"), L("ui-stats-share"))
        if report.countries.isEmpty { noRows }
        let top = report.countries.first?.visitors ?? 0
        ForEach(report.countries, id: \.code) { row in
            let country = row.code.flatMap { Labels.shared.locale.localizedString(forRegionCode: $0) }
            line(country ?? L("ui-stats-country-unknown"), count: row.visitors, top: top,
                 extra: statsShare(part: row.visitors, total: report.totals.uv), muted: country == nil)
        }
        Spacer(minLength: theme.spacing(1))
        if let url = URL(string: "https://db-ip.com/") {
            Link(L("ui-stats-geo-credit"), destination: url)
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.statusInfo))
                .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(1))
        }
    }

    @ViewBuilder private var errors: some View {
        if let rows = stats.errors {
            errorLine(nil)
            if rows.isEmpty { noRows }
            LazyVStack(spacing: 0) {
                ForEach(rows.indices, id: \.self) { index in
                    errorLine(rows[index]).rokanTooltip(rows[index].ua)
                }
            }
        } else {
            Spinner().frame(maxWidth: .infinity).padding(theme.spacing(3))
        }
    }

    private func errorLine(_ row: StatsError?) -> some View {
        PanelTableRow(header: row == nil) {
            Text(row.map { manageTime(stamp: UInt64(clamping: $0.atMs / 1000), seconds: true) } ?? L("ui-manage-time"))
                .numeric().frame(width: CGFloat(theme.metrics.h44 * 3), alignment: .leading)
            Text(row?.ip ?? L("ui-stats-ips")).font(Font(theme.font(row == nil ? .small : .mono)))
                .truncationMode(.middle).frame(width: CGFloat(theme.metrics.h56 * 3), alignment: .leading)
            Text(row?.method ?? L("ui-stats-method")).frame(width: CGFloat(theme.metrics.h32 * 2), alignment: .leading)
            Text(row?.path ?? L("ui-files-path")).font(Font(theme.font(row == nil ? .small : .mono)))
                .truncationMode(.middle).rokanTooltip(row?.path ?? "", when: .truncated).frame(maxWidth: .infinity, alignment: .leading)
            Text(row.map { String($0.status) } ?? L("ui-stats-statuses"))
                .foregroundStyle(theme.color(row.map { $0.status >= 500 ? .textAlert : .statusWarn } ?? .textTertiary))
                .frame(width: column, alignment: .trailing)
        }
    }
}

struct StatsSettingsDialog: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        @Bindable var stats = store.stats
        let theme = settings.theme
        let saving = store.refused(.statistics)
        FormDialog(title: L("ui-stats-settings").replacingOccurrences(of: "…", with: ""), close: { stats.editing = false }, width: .compact) {
            HStack {
                Text(L("ui-stats-retention"))
                TextInput("ui-stats-retention", text: $stats.retention, identifier: "stats-retention", showsLabel: false)
                    .frame(width: CGFloat(theme.metrics.h32 * 3))
            }
            Text(L("ui-stats-retention-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .fixedSize(horizontal: false, vertical: true)
            if let error = stats.saveError { PanelBanner(title: error, alert: true) }
        } actions: {
            Button(L("ui-cancel")) { stats.editing = false }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-save")) { store.saveStatsSettings() }
                .keyboardShortcut(.defaultAction).buttonStyle(RokanButtonStyle(kind: .primary))
                .disabled(stats.settings == nil)
        }.disabled(saving).interactiveDismissDisabled(saving)
    }
}
