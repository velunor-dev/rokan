// Terminal preferences. Persist font family names so all styles resolve from the same choice.
// The saved family is listed even when it is not installed.
import AppKit
import RokanKit
import SwiftUI

struct TerminalSection: View {
    let rows: SettingsRows
    @Environment(SettingsStore.self) private var settings

    static func fontFamilies(current: String) -> [String] {
        let names = NSFontManager.shared.availableFontNames(with: .fixedPitchFontMask) ?? []
        return Set(names.compactMap { NSFont(name: $0, size: 12)?.familyName } + [current]).sorted()
    }

    var body: some View {
        let snapshot = settings.snapshot
        let fontStatus = rows.status("terminal-font")
        let osc52Status = rows.status("osc52-write")
        let metaStatus = rows.status("option-as-meta")
        let size = rows.stepper("terminal-font-size")
        let scrollback = rows.stepper("scrollback")
        VStack(alignment: .leading, spacing: settings.theme.spacing(4)) {
            SettingsGroup(titleID: "ui-terminal-font") {
                SettingRow(titleID: "ui-terminal-font", labelID: "ui-settings-font", hintID: "ui-terminal-font-hint", error: fontStatus.error) {
                    Dropdown(
                        titleID: "ui-terminal-font", identifier: "terminal-font",
                        choices: Self.fontFamilies(current: snapshot.terminalFont).map {
                            Choice(value: $0, title: $0, identifier: "font-\($0)",
                                   font: NSFont(name: $0, size: CGFloat(settings.theme.metrics.body)))
                        },
                        selected: snapshot.terminalFont
                    ) { font in
                        fontStatus.run { try await settings.setTerminalFont(font) }
                    }
                }
                SettingRow(titleID: "ui-terminal-font-size", labelID: "ui-settings-font-size", error: size.status.error) {
                    NumberStepper(
                        titleID: "ui-terminal-font-size", identifier: "terminal-font-size", model: size,
                        saved: snapshot.terminalFontSize, setting: .fontSize
                    ) { try await settings.setTerminalFontSize($0) }
                }
            }
            SettingsGroup(titleID: "ui-settings-behavior") {
                SettingRow(titleID: "ui-scrollback", hintID: "ui-scrollback-hint", error: scrollback.status.error) {
                    NumberStepper(
                        titleID: "ui-scrollback", identifier: "scrollback", model: scrollback,
                        saved: snapshot.scrollback, setting: .scrollback
                    ) { try await settings.setScrollback($0) }
                }
                SettingRow(titleID: "ui-osc52-write", hintID: "ui-osc52-write-hint", error: osc52Status.error) {
                    Toggle(L("ui-osc52-write"), isOn: Binding(get: { osc52Status.value(snapshot.osc52Write) }, set: { allowed in
                        osc52Status.run(pending: allowed) { try await settings.setOsc52Write(allowed) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("osc52-write")
                }
                SettingRow(titleID: "ui-option-as-meta", error: metaStatus.error) {
                    Toggle(L("ui-option-as-meta"), isOn: Binding(get: { metaStatus.value(snapshot.optionAsMeta) }, set: { on in
                        metaStatus.run(pending: on) { try await settings.setOptionAsMeta(on) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("option-as-meta")
                }.rokanTooltip(L("ui-tip-option-meta"))
            }
        }
    }
}
