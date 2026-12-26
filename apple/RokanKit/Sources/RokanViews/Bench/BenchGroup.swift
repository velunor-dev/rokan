import RokanCore
import RokanKit
import SwiftUI

struct BenchGroup: View {
    let connection: String
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(HostsStore.self) private var hosts
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @State private var open = true

    enum Action { case start, progress, install, update, unsupported, offline }

    static func action(_ availability: BenchAvailability) -> Action {
        switch availability {
        case .ready: .start
        case .running: .progress
        case .needsAgent: .install
        case .needsUpdate: .update
        case .unsupported: .unsupported
        case .offline: .offline
        }
    }

    private func show(_ page: BenchRequest.Page) {
        let name = connection == monitor.localId ? L("bench-local") : hosts.hosts.row(id: connection)?.name ?? L("bench-host")
        #if canImport(RokanMock)
        let previewNet = window.previewBench
        #else
        let previewNet = false
        #endif
        window.bench = BenchRequest(connection: connection, name: name, page: page, previewNet: previewNet)
    }

    var body: some View {
        let theme = settings.theme
        let state = app.bench.state(connection)
        let history = app.bench.history(connection)
        let count = history.isEmpty ? nil : L("ui-bench-runs", ["count": String(history.count)])
        let _ = monitor.agentVersion
        let action = Self.action(app.bench.availability(connection))
        PanelShell(title: L("bench-title"), meta: count, embedded: true, expanded: $open) {
            EmptyView()
        } content: {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(Array(history.enumerated()), id: \.element.id) { index, record in
                    Button { show(.result(record.id)) } label: {
                        HStack(spacing: theme.spacing(1)) {
                            Text(BenchResult.time(record.at)).numeric()
                            Text(summary(record)).foregroundStyle(theme.color(.text))
                                .frame(maxWidth: .infinity, alignment: .leading)
                            if !record.currentVersion {
                                Text(L("ui-bench-old"))
                            } else if let change = record.lines.first?.deltaText {
                                Text(change).foregroundStyle(theme.color(change.hasPrefix("-") ? .statusWarn : .statusOk))
                            }
                        }
                        .lineLimit(1)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .padding(.horizontal, theme.spacing(2))
                        .frame(height: CGFloat(theme.metrics.h32))
                        .background(index == 0 ? theme.color(.hoverRow) : .clear)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityIdentifier("bench-history-\(index)")
                }
                HStack(spacing: theme.spacing(1)) {
                    switch action {
                    case .start, .progress:
                        Button { show(action == .progress ? .progress : .confirm) } label: {
                            Label(buttonTitle(state), icon: .lightning)
                        }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .accessibilityIdentifier("bench-open")
                        Button(L("ui-bench-compare")) { show(.compare) }
                            .buttonStyle(RokanButtonStyle(kind: .text))
                            .accessibilityIdentifier("bench-compare")
                    case .install, .update, .unsupported, .offline:
                        BenchUnavailable(action: action, connection: connection)
                    }
                }
                .padding(theme.spacing(2))
                if case .failed(let text) = state {
                    ErrorText(text: text).padding(theme.spacing(2))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
        }
    }

    private func buttonTitle(_ state: BenchState?) -> String {
        if case .running(_, _, let stage) = state { return L("ui-bench-running") + " · " + stage }
        return L("ui-bench-open")
    }

    private func summary(_ record: BenchRecord) -> String {
        let scores = record.lines.compactMap { line -> String? in
            switch line.item {
            case .cpu: L("ui-bench-single", ["score": line.valueText])
            case .cpuMulti: L("ui-bench-multi", ["score": line.valueText])
            default: nil
            }
        }
        if !scores.isEmpty { return scores.joined(separator: " · ") }
        guard let first = record.lines.first else { return "" }
        return first.label + " " + (first.skippedText ?? first.valueText)
    }
}

struct BenchUnavailable: View {
    let action: BenchGroup.Action
    let connection: String
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var monitor
    @State private var installing = PickStatus()

    private var agent: MonitorDisplay.Agent? {
        guard var state = monitor.agent(connection: connection) else { return nil }
        if state.state == .absent { state.text = L("ui-bench-install") }
        var agent = MonitorDisplay.agent(connection, state)
        agent.actions.removeAll { $0 == .uninstall }
        return agent
    }

    var body: some View {
        let theme = settings.theme
        if action == .install || action == .update {
            if let agent {
                MonitorAgentRow(agent: agent, error: installing.error) { _ in
                    installing.run { try await monitor.installAgent(connection: connection) }
                }
                .disabled(installing.isWriting)
            }
        } else {
            Text(L(action == .unsupported ? "ui-bench-unsupported" : "ui-bench-offline"))
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
        }
    }
}
