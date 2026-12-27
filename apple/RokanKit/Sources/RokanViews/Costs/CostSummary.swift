// The three sums of the rows shown and, below, how they were converted. Amounts shrink before they are cut.
import RokanCore
import RokanKit
import SwiftUI

struct CostSummary: View {
    @Environment(CostsStore.self) private var costs
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator)
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                ForEach(costs.snapshot.summary.indexed, id: \.offset) { index, sum in
                    cell(sum)
                        .overlay(alignment: .leading) { if index > 0 { theme.color(.hairline).frame(width: line) } }
                }
            }
            .fixedSize(horizontal: false, vertical: true)
            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: line) }
            note(costs.snapshot.note)
                .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: line) }
        }
        .background(theme.color(.panel))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("costs-summary")
    }

    private func cell(_ sum: CostSum) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: 0) {
            Text(sum.title).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
                Text(sum.value).font(Font(theme.font(sum.compact ? .title : .dialogTitle, weight: .semibold))).numeric()
                    .foregroundStyle(theme.color(.textEmphasis))
                    .minimumScaleFactor(0.6)
                    .rokanTooltip(sum.value, when: .truncated)
                if let note = sum.note {
                    Text(note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).fixedSize()
                }
            }
            .frame(height: CGFloat(theme.metrics.h28))
        }
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(2))
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    private func note(_ note: CostNote) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(3)) {
            Text(note.rates.text).foregroundStyle(theme.color(note.rates.tone.color)).rokanTooltip(note.rates.text, when: .truncated)
                .accessibilityIdentifier("costs-rates")
            if let skipped = note.skipped {
                Text(skipped).rokanTooltip(skipped, when: .truncated).accessibilityIdentifier("costs-skipped")
            }
            Spacer(minLength: 0)
            RokanMenu(title: note.currency, indicator: true) {
                for choice in note.choices where choice.code != nil { entry(choice) }
                MenuEntry(title: L("ui-costs-other-currency"), icon: .gear, identifier: "costs-currency-other") {
                    window.settingsCategory = .costs
                    model.navigate(to: .settings)
                }
                MenuEntry.separator
                for choice in note.choices where choice.code == nil { entry(choice) }
            } label: {
                Text(note.currency).foregroundStyle(theme.color(.text)).frame(height: CGFloat(theme.metrics.h24))
            }
            .fixedSize()
            .accessibilityLabel(note.currency)
            .accessibilityIdentifier("costs-currency")
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(.textTertiary))
        .lineLimit(1)
        .padding(.leading, theme.spacing(3)).padding(.trailing, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h32))
    }

    private func entry(_ choice: CurrencyChoice) -> MenuEntry {
        MenuEntry.choice(title: choice.title, checked: choice.chosen, identifier: "costs-currency-\(choice.code ?? "none")") {
            window.costsStatus.run { try await settings.setCostCurrency(choice.code) }
        }
    }
}
