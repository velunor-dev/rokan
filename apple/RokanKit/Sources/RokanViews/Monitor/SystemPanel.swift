// The system panel reads cached configuration even when the monitor panel is not following this terminal.
// Local sessions use the app's launch shell. A shell started later inside a terminal does not change it.
import RokanCore
import RokanKit
import SwiftUI

struct SystemPanel: View {
    @Environment(SessionsStore.self) private var sessions
    @Environment(HostsStore.self) private var hosts
    @Environment(MonitorStore.self) private var monitor

    private static let shell: String = {
        let path = ProcessInfo.processInfo.environment["SHELL"] ?? ""
        return path.hasPrefix("/") ? path : "/bin/sh"
    }()

    static func lines(focused: SessionTarget?, hosts: HostsStore, monitor: MonitorStore) -> [DetailLine]? {
        if focused == .local {
            let uptime = monitor.localUsage?.uptimeText ?? ""
            return [
                .init(id: "uptime", title: L("hosts-column-uptime"), value: uptime.isEmpty ? MonitorDisplay.dash : uptime, mono: false),
                .init(id: "shell", title: L("ui-system-shell"), value: shell, mono: true),
            ]
        }
        guard let id = MonitorDisplay.connection(of: focused) else { return nil }
        _ = hosts.snapshot.revision
        return hosts.hosts.row(id: id).map { hostDetails(row: $0, usage: monitor.usage[id]).lines }
    }

    var body: some View {
        let focused = sessions.focusedSession?.target
        if let id = MonitorDisplay.connection(of: focused, localId: monitor.localId),
           let lines = Self.lines(focused: focused, hosts: hosts, monitor: monitor) {
            SystemDetails(connection: id, lines: lines).id(id)
        } else {
            EmptyPage("ui-monitor-none", identifier: "system-none")
        }
    }
}

private struct SystemDetails: View {
    let connection: String
    let lines: [DetailLine]
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings
    @State private var configOpen = true
    #if canImport(RokanMock)
    @Environment(WindowState.self) private var window
    #endif
    @State private var hostOpen = true
    @State private var refreshing = PickStatus()
    @State private var changing = PickStatus()
    @Environment(\.confirmer) private var confirmer

    private var collected: String? {
        guard let at = monitor.infoAt(connection: connection) else { return nil }
        let time = displayDate(seconds: Int64(clamping: at), style: .collected)
        return L("ui-system-collected", ["time": time])
    }

    var body: some View {
        let theme = settings.theme
        let info = monitor.info(connection: connection)
        let local = connection == monitor.localId
        ScrollView(.vertical) {
            VStack(spacing: 0) {
                PanelShell(title: L("ui-system-config"), meta: collected, embedded: true, expanded: $configOpen) {
                    IconButton(symbol: .arrowClockwise, label: L("ui-system-refresh"), size: .inline, animateIcon: true, action: {
                        configOpen = true
                        refreshing.run { try await monitor.refreshInfo(connection: connection) }
                    }, identifier: "system-config-refresh")
                    .disabled(refreshing.isWriting)
                } content: {
                    VStack(alignment: .leading, spacing: 0) {
                        if let error = refreshing.error {
                            ErrorText(text: error).padding(theme.spacing(2))
                        }
                        group(.cpu, "cpu", L("ui-monitor-cpu"), info)
                        group(.memory, "memory", L("ui-monitor-memory"), info)
                        group(.disk, "disk", L("ui-system-disk"), info)
                        group(.gpu, "gpu", L("ui-monitor-gpu"), info)
                        group(.system, "system", L("hosts-column-os"), info)
                    }
                }
                BenchGroup(connection: connection)
                PanelShell(title: L(local ? "ui-system-local" : "ui-system-host"), embedded: true, expanded: $hostOpen) {
                    EmptyView()
                } content: {
                    let rows = lines.filter { line in
                        if line.id == "os" { return !info.contains { $0.key == "monitor-info-os" } }
                        if line.id == "kernel" { return !info.contains { $0.key == "monitor-info-kernel" } }
                        return true
                    }
                    section(local ? L("ui-system-runtime") : L("ui-editor-connection"), rows, id: "system",
                            agent: local ? nil : monitor.agent(connection: connection))
                }
            }
            .overlayScrollers(fade: .panel)
        }
        #if canImport(RokanMock)
        .onAppear { if window.previewBench { configOpen = false } }
        #endif
    }

    @ViewBuilder private func group(_ group: InfoGroup, _ id: String, _ title: String, _ info: [InfoLine]) -> some View {
        let rows = info.filter { $0.group == group }
        let theme = settings.theme
        if !rows.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                Text(title).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("system-config-\(id)")
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    KeyValueLine(title: row.label, value: row.value, identifier: "system-config-\(id)-\(index)")
                        .rokanTooltip([row.label, row.model].compactMap { $0 }.joined(separator: " · "), when: .truncated)
                        .accessibilityHint(row.model ?? "")
                }
            }
            .padding(.horizontal, theme.spacing(3))
            .padding(.vertical, theme.spacing(1))
        }
    }

    private func section(_ title: String, _ rows: [DetailLine], id: String, agent: MonitorAgent? = nil) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(title).font(Font(theme.font(.body))).fontWeight(.semibold)
                .foregroundStyle(theme.color(.textSecondary))
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier(id)
            HostInspector.lines(theme, rows, identifier: id)
            if let agent, showSystemAgent(state: agent.state, failed: agent.failed) {
                HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
                    Text(L("ui-system-agent")).foregroundStyle(theme.color(.textTertiary))
                    Spacer(minLength: 0)
                    Text(verbatim: agent.text)
                        .foregroundStyle(theme.color(.text))
                        .accessibilityIdentifier("monitor-agent-text")
                    if agent.state == .running {
                        Button(L("monitor-agent-uninstall-action")) {
                            MonitorAgentRow.act(.uninstall, connection: connection, store: monitor, status: changing, confirmer: confirmer)
                        }
                        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                        .disabled(changing.isWriting)
                        .accessibilityIdentifier("monitor-agent-uninstall")
                    }
                }
                .font(Font(theme.font(.body)))
                if !agent.note.isEmpty {
                    Text(verbatim: agent.note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
                if let error = changing.error, !error.isEmpty { ErrorText(text: error) }
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .padding(.vertical, theme.spacing(2))
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
    }
}
