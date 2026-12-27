// Process panel for the focused terminal. Claim by panel instance through ProcessesStore and invalidate pending
// status on target changes so results cannot follow focus to another host. Load columns outside body because
// an uncached record costs a Rust read on each lookup. Mounting must leave focus in the terminal.
import RokanCore
import RokanKit
import SwiftUI

struct ProcessesPanel: View {
    enum Content: Equatable {
        case none, off, localOff, busy(String), sentence(String), agent(String, connection: String), table
    }

    enum Lead: Equatable {
        case count(String), result(String)
    }

    @Environment(SessionsStore.self) private var sessions
    @Environment(MonitorStore.self) private var monitor
    @Environment(ProcessesStore.self) private var processes
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @State private var owner = UUID().uuidString
    @State private var enabling = PickStatus()
    @State private var width: CGFloat = 0
    @State private var columns: [LayoutColumn] = []

    static func content(focused: SessionTarget?, target: String?, enabled: Bool, localEnabled: Bool = true, snapshot: ProcessesSnapshot) -> Content {
        guard focused != nil else { return .none }
        guard enabled else { return .off }
        if focused == .local && !localEnabled { return .localOff }
        guard let target, snapshot.connection == target else { return .sentence("") }
        switch presentation(snapshot) {
        case .busy: return .busy(snapshot.note)
        case .sentence:
            return snapshot.status == .needsAgent ? .agent(snapshot.note, connection: target) : .sentence(snapshot.note)
        case .table, .empty, .noMatch: return .table
        }
    }

    private static func presentation(_ snapshot: ProcessesSnapshot) -> ProcessContent {
        processContent(status: snapshot.status, total: snapshot.total, shown: snapshot.shown, filtered: !snapshot.filter.isEmpty)
    }

    static func lead(_ snapshot: ProcessesSnapshot, held: Bool, status: PickStatus) -> Lead {
        if let error = status.error { return .result(error) }
        _ = Labels.shared.language
        let count = labelCount(id: "ui-processes-count", n: snapshot.total)
        return .count(held ? "\(count) \u{00B7} \(L("ui-processes-order-held"))" : count)
    }

    static func failure(_ content: Content, error: String?) -> String? {
        content == .off ? nil : error
    }

    var body: some View {
        let focused = sessions.focusedSession?.target
        let target = MonitorFollow.target(focused: focused, enabled: monitor.enabled, visible: window.visible, localId: settings.monitorLocal ? monitor.localId : nil)
        let content = Self.content(focused: focused, target: target, enabled: monitor.enabled, localEnabled: settings.monitorLocal, snapshot: processes.snapshot)
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            if let failure = Self.failure(content, error: enabling.error) {
                ErrorText(text: failure)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.top, theme.spacing(2))
                    .accessibilityIdentifier("processes-enable-error")
            }
            self.content(content)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("processes-panel")
        .onAppear {
            _ = window.processesStatus.start()
            processes.claim(owner, connection: target)
            load()
        }
        .onChange(of: target) { _, target in
            _ = window.processesStatus.start()
            processes.follow(target, by: owner)
        }
        .onChange(of: processes.snapshot.columns) { load() }
        .onChange(of: settings.tables["processes"]) { load() }
        .onDisappear { processes.release(owner) }
    }

    private var record: ColumnRecord {
        ProcessTable.record(store: processes, settings: settings, status: window.processesStatus)
    }

    private func load() {
        columns = record.columns()
    }

    @ViewBuilder private func content(_ content: Content) -> some View {
        let theme = settings.theme
        switch content {
        case .none:
            EmptyPage("ui-monitor-none", identifier: "processes-none")
        case .localOff:
            LocalMonitorOff()
        case .off:
            MonitorOff(page: "processes", enabling: enabling)
        case .agent(let text, let connection):
            ScrollView { AgentRequired(title: text, connection: connection).id(connection) }
        case .busy(let text), .sentence(let text):
            HStack(spacing: theme.spacing(2)) {
                if case .busy = content {
                    Spinner().frame(width: CGFloat(theme.metrics.icon), height: CGFloat(theme.metrics.icon))
                }
                Text(verbatim: text)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.textTertiary))
                    .accessibilityIdentifier("processes-status")
            }
            .padding(theme.spacing(3))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        case .table:
            listing
        }
    }

    private var listing: some View {
        let theme = settings.theme
        let snapshot = processes.snapshot
        let record = record
        return VStack(alignment: .leading, spacing: 0) {
            header
            if snapshot.status == .stale {
                ErrorText(text: snapshot.note)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .rokanTooltip(snapshot.note, when: .truncated)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.bottom, theme.spacing(1))
                    .accessibilityIdentifier("processes-stale")
            }
            Group {
                if Self.presentation(snapshot) == .noMatch {
                    NoMatches(title: L("ui-processes-empty"), page: "processes") { processes.setFilter("") }
                } else if processes.rows.isEmpty {
                    EmptyPage("ui-processes-empty", identifier: "processes-empty")
                } else {
                    ProcessTable(
                        store: processes, record: record, columns: columns, theme: theme, width: width,
                        actions: ProcessActions(store: processes, window: window, confirmer: confirmer), owner: owner
                    )
                    .choosesColumns { ColumnChooser(identifier: "processes-columns-panel", record: record, close: $0) }
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                }
            }
        }
    }

    private var header: some View {
        let theme = settings.theme
        return PanelHeader {
            switch Self.lead(processes.snapshot, held: processes.held, status: window.processesStatus) {
            case .count(let count):
                Text(verbatim: count).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    .accessibilityIdentifier("processes-count")
            case .result(let result):
                ErrorText(text: result, role: .small)
                    .rokanTooltip(result, when: .truncated)
                    .accessibilityIdentifier("processes-result")
            }
            Spacer(minLength: 0)
            CommandField(text: processes.snapshot.filter, placeholder: L("ui-processes-filter"), identifier: "processes-filter") {
                processes.setFilter($0)
            }
            .frame(minWidth: CGFloat(theme.metrics.h28) * 2, maxWidth: CGFloat(theme.metrics.h28) * 6)
            .layoutPriority(1)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("processes-header")
    }
}
