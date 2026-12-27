import RokanCore
import RokanKit
import SwiftUI

struct CronTableView: View {
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    @State private var search = ""
    @State private var paused = false
    @State private var collapsed = Set<String>()
    private var theme: Theme { settings.theme }
    private var account: String { hosts.hosts.row(id: store.snapshot.connection)?.user ?? "" }
    typealias Job = ManageStore.Job

    var body: some View {
        let view = store.cron.map { cronView(list: $0, account: account, search: search, paused: paused, collapsed: Array(collapsed)) }
        ManageToolbar {
            SegControl(labelID: "ui-panel-filter", choices: [
                Choice(value: false, title: L("ui-manage-all"), identifier: "cron-all", detail: String(store.jobCount)),
                Choice(value: true, title: L("ui-manage-paused"), identifier: "cron-paused", detail: String(view?.paused ?? 0))
            ], selected: paused, size: .compact) { paused = $0 }.fixedSize()
        } actions: {
            ManageSearch(key: "ui-manage-search-command", text: $search)
            Button { store.edit(.user) } label: {
                Label(L("ui-manage-new"), icon: .plus)
            }.buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.refused(.cron(source: .user)))
        }
        columns(nil).padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h28))
        ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(view?.groups ?? [], id: \.title) { group in
                        groupView(group.title, group.source, group.jobs, group.error)
                    }
                }
            }
            .onMoveCommand { direction in
                guard let job = store.job else { return }
                let order = view?.visible ?? []
                if let next = order.neighbour(of: job, moving: direction, vertical: true) {
                    store.job = next
                    proxy.scrollTo(next)
                }
            }
        }
    }

    private func groupView(_ title: String, _ source: CronSource?, _ shown: [Job], _ error: ManageFailure?) -> some View {
        PanelShell(title: title, meta: error == nil ? String(shown.count) : nil, embedded: true,
                   expanded: Binding(get: { !collapsed.contains(title) }, set: {
                       if $0 { collapsed.remove(title) } else { collapsed.insert(title) }
                   }), expansionRows: shown.count) {
            if let source, error == nil {
                IconButton(symbol: .clockCounterClockwise, label: L("ui-manage-backups"), size: .inline) {
                    store.history(source)
                }
                IconButton(symbol: .plus, label: L("ui-manage-new"), size: .inline) {
                    store.edit(source)
                }.disabled(store.refused(.cron(source: source)))
            }
        } content: {
            if let error {
                let issue = ManageStore.Issue(error)
                Button { store.issue = issue } label: {
                    ListRow(text: L("ui-manage-load-error") + " · " + issue.message)
                }.buttonStyle(.plain)
            }
            LazyVStack(spacing: 0) {
                ForEach(shown.indexed, id: \.element) { index, job in
                    ManageRow(id: job, current: store.job == job, select: { store.job = job }) {
                        columns(job)
                    } actions: {
                        if case .cron(let source, let entry) = job {
                            IconButton(symbol: .pencilSimple, label: L("ui-menu-edit"), size: .inline) {
                                store.edit(source, entry: entry)
                            }.disabled(store.refused(job))
                            PauseJob(source: source, entry: entry, compact: true).disabled(store.refused(job))
                        }
                        JobMenu(job: job)
                    }
                    .modifier(ExpansionRow(index: index))
                }
            }.background(theme.color(.background))
        }
    }

    private func columns(_ job: Job?) -> some View {
        let m = theme.metrics
        let command = job.map(jobCommand)
        let state = job.map(jobState)
        return HStack(spacing: theme.spacing(1)) {
            Text(job.map(jobSchedule) ?? L("ui-manage-frequency"))
                .font(Font(theme.font(job == nil ? .small : .body)))
                .rokanTooltip(job.map(jobExpression) ?? "", when: .truncated).frame(width: CGFloat(m.h44 * 4), alignment: .leading)
            Text(command ?? L("ui-manage-command")).rokanTooltip(command ?? "", when: .truncated).frame(maxWidth: .infinity, alignment: .leading)
            HStack(spacing: theme.spacing(1)) {
                Text(job.map { jobUser(job: $0, account: account) } ?? L("ui-manage-user")).frame(width: CGFloat(m.h32 * 2), alignment: .leading)
                let next = job.map { jobNext(job: $0, now: store.nowSeconds) } ?? L("ui-manage-next")
                Text(next).rokanTooltip(next, when: .truncated).frame(width: CGFloat(m.h40 * 3), alignment: .leading)
                SwiftUI.Group {
                    if state == .paused { Mark(text: L("ui-manage-paused")) }
                    else { Text(job.map(jobStatus) ?? L("ui-manage-status")) }
                }.frame(width: CGFloat(m.h32 * 2), alignment: .leading)
            }.font(Font(theme.font(job == nil ? .small : .body)))
            if job == nil { Spacer().frame(width: CGFloat(m.h28 * 3)) }
        }
        .font(Font(theme.font(job == nil ? .small : .mono))).lineLimit(1)
        .foregroundStyle(theme.color(state != .enabled ? .textTertiary : .text))
    }
}

private struct PauseJob: View {
    let source: CronSource
    let entry: CronEntry
    var compact = false
    @Environment(ManageStore.self) private var store

    var body: some View {
        let pause = entry.state != .paused
        let title = L(pause ? "ui-manage-pause" : "ui-manage-resume")
        let action = {
            store.edit(source, entry: entry, change: .pause(line: entry.line, paused: pause))
        }
        if compact {
            IconButton(symbol: pause ? .pause : .play, label: title, size: .inline) { _ = action() }
        } else {
            Button { _ = action() } label: { Label(title, icon: pause ? .pause : .play) }
        }
    }
}

struct JobMenu: View {
    let job: ManageStore.Job
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var deleting = false

    var body: some View {
        let title = jobTitle(job: job)
        RokanMenu(title: title) {
            switch job {
            case .cron(let source, let entry):
                MenuEntry(title: L("ui-menu-edit") + "…", icon: .pencilSimple) { store.edit(source, entry: entry) }
                let pause = entry.state != .paused
                MenuEntry(title: L(pause ? "ui-manage-pause" : "ui-manage-resume"), icon: pause ? .pause : .play) {
                    store.edit(source, entry: entry, change: .pause(line: entry.line, paused: pause))
                }
                MenuEntry(title: L("ui-manage-backups") + "…", icon: .clockCounterClockwise) { store.history(source) }
                MenuEntry.separator
                MenuEntry(title: L("ui-manage-delete") + "…", icon: .trash, danger: true) { deleting = true }
            case .timer(let scope, let timer):
                let enabled = timer.state == .enabled
                MenuEntry(title: L(enabled ? "manage-disable-timer" : "manage-enable-timer"), icon: .power) {
                    store.timer(scope, timer, enabled ? .disable : .enable)
                }
                MenuEntry(title: L("manage-run"), icon: .play) { store.timer(scope, timer, .run) }
            }
        } label: {
            Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall)).accessibilityLabel(L("ui-more") + " " + title)
        }
        .fixedSize().disabled(store.refused(job))
        .sheet(isPresented: $deleting) {
            ConfirmDialog(title: L("ui-manage-delete-title"), description: jobCommand(job: job), action: L("ui-delete"), danger: true,
                          cancel: { deleting = false }, confirm: {
                              deleting = false
                              if case .cron(let source, let entry) = job {
                                  store.edit(source, entry: entry, change: .delete(line: entry.line))
                              }
                          })
        }
    }
}

struct CronInspector: View {
    let job: ManageStore.Job
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    private var theme: Theme { settings.theme }
    @State private var schedule = true
    @State private var command = true
    @State private var origin = true
    @State private var lastBackup: UInt64?

    var body: some View {
        if case .cron(let source, let entry) = job {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Button { store.edit(source, entry: entry) } label: { Label(L("ui-menu-edit") + "…", icon: .pencilSimple) }
                PauseJob(source: source, entry: entry)
                Spacer()
            }.buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(store.refused(job))
        }
        PanelShell(title: L("ui-manage-schedule"), monitor: true, expanded: $schedule) {} content: {
            VStack(spacing: 0) {
                switch job {
                case .cron(_, let entry):
                    if !entry.summary.isEmpty { line("ui-manage-frequency", entry.summary) }
                    KeyValueLine(title: L("ui-manage-expression"), value: entry.expression, mono: true,
                                 color: entry.summary.isEmpty ? .text : .textSecondary, identifier: "ui-manage-expression")
                    CronRuns(dates: entry.state == .paused || entry.expression == "@reboot" ? [] : entry.nextRuns).padding(.horizontal, theme.spacing(2))
                case .timer(_, let timer):
                    line("ui-manage-expression", timer.expression)
                    line("ui-manage-next", jobNext(job: job, now: store.nowSeconds))
                    line("ui-manage-related-service", timer.service)
                    line("ui-manage-last-result", timer.lastResult)
                    line("ui-manage-status", jobStatus(job: job))
                }
            }
        }
        if case .cron(let source, let entry) = job {
            PanelShell(title: L("ui-manage-command"), monitor: true, expanded: $command) {} content: {
                ManageCommand(text: entry.command).padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(1))
            }
            PanelShell(title: L("ui-manage-source"), monitor: true, expanded: $origin) {
                IconButton(symbol: .clockCounterClockwise, label: L("ui-manage-backups") + "…", size: .inline) {
                    store.history(source)
                }
            } content: {
                VStack(spacing: 0) {
                    let user = jobUser(job: job, account: hosts.hosts.row(id: store.snapshot.connection)?.user ?? "")
                    line("ui-manage-source", cronSourceDescription(source: source, account: user))
                    line("ui-manage-user", user)
                    line("ui-manage-comment", entry.comment)
                    if let lastBackup {
                        Text(L("ui-manage-last-change", ["time": revertTime(stamp: lastBackup, now: store.nowSeconds)]))
                            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h28), alignment: .leading)
                            .padding(.horizontal, theme.spacing(2))
                    }
                }
                .task(id: store.cron?.groups.first { $0.source == source }) {
                    lastBackup = nil
                    let time = await store.lastBackup(source)
                    if !Task.isCancelled { lastBackup = time }
                }
            }
        }
    }

    private func line(_ key: String, _ value: String) -> some View {
        KeyValueLine(title: L(key), value: value.isEmpty ? MonitorDisplay.dash : value, identifier: key)
    }
}

struct CronRuns: View {
    let dates: [UInt64]
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            Text(L("ui-manage-next-three")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .frame(height: CGFloat(theme.metrics.h28))
            if dates.isEmpty { Text(MonitorDisplay.dash) }
            ForEach(dates.prefix(3), id: \.self) { date in
                HStack {
                    let label = runLabel(stamp: date, now: store.nowSeconds)
                    Text(label.time).font(Font(theme.font(.mono)))
                    Spacer()
                    Text(label.day)
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }.frame(height: CGFloat(theme.metrics.h28))
            }
        }.frame(maxWidth: .infinity, alignment: .leading)
    }
}
