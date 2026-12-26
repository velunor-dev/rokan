// Monitoring preferences. A zero threshold disables its alert.
// Write one metric at a time to avoid overwriting concurrent changes.
import RokanCore
import RokanKit
import SwiftUI

struct MonitorSection: View {
    struct Row {
        let metric: MonitorMetric
        let titleID: String
        let labelID: String
        let identifier: String
        let value: (MonitorLimits) -> UInt32

        func save(to store: MonitorStore) -> @MainActor (UInt32) async throws -> Void {
            { [metric] in try await store.setLimit(metric, percent: $0) }
        }
    }

    static let rows = [
        Row(metric: .cpu, titleID: "ui-monitor-cpu-limit", labelID: "ui-monitor-cpu", identifier: "settings-monitor-cpu", value: \.cpu),
        Row(metric: .memory, titleID: "ui-monitor-memory-limit", labelID: "ui-monitor-memory", identifier: "settings-monitor-memory", value: \.memory),
        Row(metric: .disk, titleID: "ui-monitor-disk-limit", labelID: "ui-pin-disk", identifier: "settings-monitor-disk", value: \.disk),
    ]

    static let refreshSeconds = desktopRefreshSeconds()

    let rows: SettingsRows
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var store

    var body: some View {
        let certStatus = rows.status("cert-notice")
        let localStatus = rows.status("monitor-local")
        let enabledStatus = rows.status("monitor-enabled")
        let refreshStatus = rows.status("desktop-refresh")
        VStack(alignment: .leading, spacing: settings.theme.spacing(4)) {
            SettingsGroup(titleID: "ui-monitor-collection") {
                SettingRow(titleID: "ui-monitor-enabled", hintID: "ui-monitor-enabled-hint", error: enabledStatus.error) {
                    Toggle(L("ui-monitor-enabled"), isOn: Binding(get: { enabledStatus.value(store.enabled) }, set: { enabled in
                        enabledStatus.run(pending: enabled) { try await store.setEnabled(enabled) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-monitor-enabled")
                }
                SettingRow(titleID: "ui-monitor-local", hintID: "ui-monitor-local-hint", error: localStatus.error) {
                    Toggle(L("ui-monitor-local"), isOn: Binding(get: { localStatus.value(settings.monitorLocal) }, set: { enabled in
                        localStatus.run(pending: enabled) { try await settings.setMonitorLocal(enabled) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-monitor-local")
                }
                SettingRow(titleID: "ui-desktop-refresh", error: refreshStatus.error) {
                    Dropdown(
                        titleID: "ui-desktop-refresh", identifier: "settings-desktop-refresh",
                        choices: Self.refreshSeconds.map { seconds in
                            Choice(
                                value: String(seconds), title: labelCount(id: "ui-container-duration-second", n: seconds),
                                identifier: "settings-desktop-refresh-\(seconds)"
                            )
                        },
                        selected: String(refreshStatus.value(settings.snapshot.desktopRefreshSeconds))
                    ) { value in
                        guard let seconds = UInt32(value) else { return }
                        refreshStatus.run(pending: seconds) { try await settings.setDesktopRefreshSeconds(seconds) }
                    }
                }
                SettingRow(titleID: "ui-cert-notice", hintID: "ui-cert-notice-hint", error: certStatus.error) {
                    Toggle(L("ui-cert-notice"), isOn: Binding(get: { certStatus.value(settings.snapshot.certNotice) }, set: { enabled in
                        certStatus.run(pending: enabled) { try await settings.setCertNotice(enabled) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-cert-notice")
                }
            }
            SettingsGroup(titleID: "ui-monitor-limits", hint: L("ui-monitor-limit-hint")) {
                ForEach(Self.rows, id: \.metric) { row in
                    let stepper = rows.stepper(row.identifier)
                    SettingRow(titleID: row.titleID, labelID: row.labelID, error: stepper.status.error) {
                        NumberStepper(
                            titleID: row.titleID, identifier: row.identifier, model: stepper, saved: row.value(store.limits),
                            setting: .alertLimit, suffix: "%", save: row.save(to: store)
                        )
                    }.rokanTooltip(L("ui-tip-limit"))
                }
            }
        }
    }
}
