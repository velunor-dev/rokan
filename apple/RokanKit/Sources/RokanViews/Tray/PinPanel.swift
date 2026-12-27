// A pinned server uses the monitor's rendered values and its live chart.
import RokanCore
import RokanKit
import SwiftUI

enum PinCommand {
    case terminal, files, containers, retry, unpin, open
}

struct PinPanel: View {
    let row: PinRow
    let monitor: MonitorStore
    let error: String?
    let perform: (PinCommand) -> Void
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(2)) {
                Circle().fill(theme.color(dot)).frame(width: theme.spacing(2), height: theme.spacing(2))
                Text(row.name).bold().lineLimit(1).rokanTooltip(row.name, when: .truncated)
                Spacer(minLength: 0)
                Text(row.address).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textSecondary))
                    .lineLimit(1).truncationMode(.middle).rokanTooltip(row.address, when: .truncated)
            }
            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h40))
            separator
            if let status {
                HStack {
                    Text(status).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    if row.state == .needsTrust || row.state == .failed {
                        Button(L("ui-retry")) { perform(.retry) }.accessibilityIdentifier("pin-retry")
                    }
                }
                .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(1))
            }
            readings
            separator
            HStack(spacing: theme.spacing(1)) {
                button(L("ui-nav-terminal"), .terminal, "pin-terminal")
                button(L("ui-panel-files"), .files, "pin-files")
                if row.state == .live, monitor.connection == row.connection, monitor.host?.containers.isEmpty == false {
                    button(L("ui-nav-containers"), .containers, "pin-containers")
                }
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).padding(theme.spacing(2))
            separator
            if let error {
                ErrorText(text: error).padding(.horizontal, theme.spacing(3))
                    .accessibilityIdentifier("pin-error")
            }
            HStack {
                Button(L("ui-pin-unpin")) { perform(.unpin) }.accessibilityIdentifier("pin-unpin")
                Spacer()
                Button(L("ui-tray-open")) { perform(.open) }.accessibilityIdentifier("pin-open")
            }
            .buttonStyle(.plain).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
        }
        .frame(width: CGFloat(theme.metrics.h40) * 7)
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .floating(shadow: false)
        .colorScheme(.dark)
    }

    private var separator: some View { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }

    private var dot: ThemeColorName {
        switch row.state {
        case .live: .statusOk
        case .connecting, .reconnecting: .statusWarn
        case .needsTrust, .failed: .statusAlert
        }
    }

    private var status: String? {
        switch row.state {
        case .live: nil
        case .connecting: L("ui-pin-connecting")
        case .reconnecting: L("ui-tray-reconnecting")
        case .needsTrust: row.reason ?? L("ui-pin-needs-trust")
        case .failed: row.reason ?? L("ui-failed")
        }
    }

    private var readings: some View {
        let display = MonitorDisplay.make(target: .ssh(connection: row.connection, name: row.name),
                                          enabled: row.state == .live && monitor.enabled, followed: monitor.connection,
                                          host: monitor.host, points: monitor.points, tier: .live, network: monitor.network, io: monitor.io)
        let live: MonitorDisplay.Live? = if case .live(let value) = display.state { value } else { nil }
        let host = live == nil ? nil : monitor.host
        let usage = host?.usage
        let disk = live?.filesystems.max { ($0.fraction ?? -1) < ($1.fraction ?? -1) }
        return VStack(spacing: 0) {
            metric(L("ui-monitor-cpu"), usage?.cpu, usage?.cpuText, usage?.cpuReadingLevel, "pin-cpu", alarm: usage?.cpuLevel)
            metric(L("ui-monitor-memory"), usage?.memory, host?.text.memory, usage?.memoryReadingLevel, "pin-memory", alarm: usage?.memoryLevel)
            metric(disk?.path ?? L("ui-pin-disk"), usage?.disk, disk?.share ?? usage?.diskText, usage?.diskReadingLevel, "pin-disk")
            if let live {
                AreaChart(chart: live.cpuChart, height: CGFloat(theme.metrics.h40 * 2), label: L("ui-pin-cpu-trend"),
                          value: live.cpu.text, identifier: "pin-cpu-chart")
            }
            HStack {
                Text(L("ui-monitor-network"))
                Spacer()
                Text("↓ \(shown(host?.text.rx)) ↑ \(shown(host?.text.tx))").numeric()
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
        }
    }

    private func metric(_ label: String, _ raw: UInt16?, _ text: String?, _ level: MonitorLevel?, _ id: String, alarm: MonitorLevel? = nil) -> some View {
        let value = MonitorDisplay.Value(text: shown(raw == nil ? nil : text), level: level ?? .normal, fraction: raw.map { Double($0) / 1000 }, alarm: alarm ?? .normal)
        return LiveMonitor.usage(theme, label, value, identifier: id)
    }

    private func shown(_ text: String?) -> String {
        guard let text, !text.isEmpty else { return "–" }
        return text
    }

    private func button(_ label: String, _ command: PinCommand, _ id: String) -> some View {
        Button { perform(command) } label: { Text(label).frame(maxWidth: .infinity) }
            .accessibilityIdentifier(id)
    }
}
