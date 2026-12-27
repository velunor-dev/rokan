// Settings of the costs. The core lists the currencies and offers the reminder days it accepts.
import RokanCore
import RokanKit
import SwiftUI

struct CostsSection: View {
    private static let days: [UInt16] = [30, 14, 7, 3]

    let rows: SettingsRows
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let reminder = rows.status("cost-reminder")
        let lookup = rows.status("cost-lookup")
        let currency = rows.status("cost-currency")
        let off = "off"
        let choices = settings.currencyChoices()
        VStack(alignment: .leading, spacing: settings.theme.spacing(4)) {
            SettingsGroup(titleID: "ui-costs-reminders", hint: L("ui-costs-reminders-hint")) {
                SettingRow(titleID: "ui-costs-reminder", hint: labelCount(id: "ui-costs-reminder-hint", n: UInt32(settings.snapshot.costReminder ?? 0)),
                           error: reminder.error) {
                    Dropdown(
                        titleID: "ui-costs-reminder", identifier: "settings-cost-reminder",
                        choices: Self.days.map {
                            Choice(value: "\($0)", title: labelCount(id: "ui-costs-reminder-days", n: UInt32($0)), identifier: "settings-cost-reminder-\($0)")
                        } + [Choice(value: off, title: L("ui-costs-off"), identifier: "settings-cost-reminder-off")],
                        selected: reminder.value(settings.snapshot.costReminder.map(String.init) ?? off)
                    ) { value in
                        reminder.run(pending: value) { try await settings.setCostReminder(UInt16(value)) }
                    }
                }
            }
            SettingsGroup(titleID: "ui-cert-domains") {
                SettingRow(titleID: "ui-costs-lookup", hintID: "ui-costs-lookup-hint", error: lookup.error) {
                    Toggle(L("ui-costs-lookup"), isOn: Binding(get: { lookup.value(settings.snapshot.costLookup) }, set: { on in
                        lookup.run(pending: on) { try await settings.setCostLookup(on) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-cost-lookup")
                }
            }
            SettingsGroup(titleID: "ui-costs-totals") {
                SettingRow(titleID: "ui-costs-currency", hintID: "ui-costs-currency-hint", error: currency.error) {
                    Dropdown(
                        titleID: "ui-costs-currency", identifier: "settings-cost-currency",
                        choices: choices.map { Choice(value: $0.code ?? "", title: $0.title, identifier: "settings-cost-currency-\($0.code ?? "none")") },
                        selected: currency.value(choices.first(where: \.chosen)?.code ?? "")
                    ) { value in
                        currency.run(pending: value) { try await settings.setCostCurrency(value.isEmpty ? nil : value) }
                    }
                }
            }
        }
    }
}
