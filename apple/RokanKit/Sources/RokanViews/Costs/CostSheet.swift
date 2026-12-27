// The form of a record. The core holds what is entered, checks it and writes every text; a field tells it when it was left.
// The dialog closes when the core has no form any more, after saving as well as after a lock, and keeps its last content
// while it leaves. Return and Escape belong to an open menu or calendar. A refusal stands beside the buttons, which stay in
// view however long the list of domains is.
import RokanCore
import RokanKit
import SwiftUI

struct CostsPresentation: ViewModifier {
    @Environment(CostsStore.self) private var costs

    func body(content: Content) -> some View {
        content
            .overlay { Scrim(shown: costs.form != nil) }
            .sheet(isPresented: Binding(get: { costs.form != nil }, set: { if !$0 { costs.update { $0.closeForm() } } })) {
                CostSheet()
            }
    }
}

struct CostSheet: View {
    private static let cycles: [(CostCycle, String)] = [
        (.month, "ui-costs-cycle-month"), (.quarter, "ui-costs-cycle-quarter"), (.halfYear, "ui-costs-cycle-half-year"),
        (.year, "ui-costs-cycle-year"), (.twoYears, "ui-costs-cycle-two-years"), (.threeYears, "ui-costs-cycle-three-years"),
        (.custom, "ui-costs-cycle-custom"), (.once, "ui-costs-cycle-once"), (.usage, "ui-costs-cycle-usage"),
    ]
    private static let units: [(CostUnit, String)] = [(.day, "ui-costs-unit-day"), (.month, "ui-costs-unit-month"), (.year, "ui-costs-unit-year")]

    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var last: CostForm?
    @State private var listOpen = false
    private var theme: Theme { settings.theme }

    var body: some View {
        Group {
            if let form = costs.form ?? last { dialog(form) }
        }
        .dropdownHost()
        .backgroundPreferenceValue(DropdownKey.self) { request in
            Color.clear.onChange(of: request != nil, initial: true) { _, open in listOpen = open }
        }
        .onChange(of: costs.form, initial: true) { _, form in if let form { last = form } }
    }

    private func edit(_ change: CostFormChange) {
        costs.update { $0.editForm(change: change) }
    }

    private func close() {
        costs.update { $0.closeForm() }
    }

    private func dialog(_ form: CostForm) -> some View {
        let width: FormDialog<AnyView, AnyView>.Width = switch form.kind {
        case .domains: .standard
        case .renew: .compact
        case .host, .domain: .small
        }
        return FormDialog(title: form.title, close: close, width: width, windowHeight: window.size.height) {
            AnyView(fields(form))
        } actions: {
            AnyView(actions(form))
        }
        .disabled(form.saving).interactiveDismissDisabled(form.saving)
    }

    @ViewBuilder private func fields(_ form: CostForm) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(3)) {
            switch form.kind {
            case .host:
                hosts(form)
                HStack(alignment: .top, spacing: theme.spacing(2)) {
                    TextInput("ui-key-name", text: text(form.name) { .name(text: $0) }, identifier: "cost-name", error: problem(form, .name)) { left(.name) }
                    vendor(form)
                }
                price(form)
                if form.due != nil || form.autoRenew != nil {
                    HStack(alignment: .top, spacing: theme.spacing(2)) {
                        due(form, label: L("ui-costs-due"))
                        autoRenew(form)
                    }
                }
                notes(form)
            case .domains:
                domains(form)
                if !form.results.isEmpty { results(form) }
                HStack(alignment: .top, spacing: theme.spacing(2)) {
                    price(form)
                    autoRenew(form)
                }
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    vendor(form)
                    hint(L("ui-costs-domains-note"))
                }
            case .domain:
                source(form)
                HStack(alignment: .top, spacing: theme.spacing(2)) {
                    price(form)
                    autoRenew(form)
                }
                vendor(form)
                notes(form)
            case .renew:
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    HStack(alignment: .top, spacing: theme.spacing(2)) {
                        due(form, label: L("ui-costs-new-due"))
                        amount(form, showsLabel: true).frame(width: 4 * CGFloat(theme.metrics.h44))
                    }
                    if let note = form.dueNote { hint(note).accessibilityIdentifier("cost-due-note") }
                }
            }
        }
    }

    @ViewBuilder private func actions(_ form: CostForm) -> some View {
        if let error = form.error {
            ErrorText(text: error, role: .small).lineLimit(3).rokanTooltip(error, when: .multiline)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityIdentifier("cost-form-error")
        } else if let note = form.lookupNote {
            hint(note).frame(maxWidth: 10 * theme.spacing(6), alignment: .leading).accessibilityIdentifier("cost-lookup-note")
            Spacer(minLength: 0)
        }
        Button(L("ui-cancel"), action: close)
            .buttonStyle(RokanButtonStyle(kind: .text))
            .accessibilityIdentifier("cost-form-cancel")
        Button { costs.update { $0.saveForm() } } label: {
            if form.saving { Spinner() }
            Text(form.save)
        }
        .buttonStyle(RokanButtonStyle(kind: .primary))
        .keyboardShortcut(listOpen ? nil : .defaultAction)
        .disabled(!form.canSave)
        .accessibilityIdentifier("cost-form-save")
    }

    private func hosts(_ form: CostForm) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            LabeledField(title: L("ui-key-related")) {
                MultiSelect(
                    label: L("ui-key-related"), placeholder: L("ui-costs-pick-hosts"),
                    choices: form.hosts.map { Choice(value: $0.connection, title: $0.name, identifier: "cost-host-\($0.connection)") },
                    chosen: Set(form.hosts.filter(\.chosen).map(\.connection)), identifier: "cost-hosts", hint: L("ui-costs-pick-hosts-hint")
                ) { edit(.host(connection: $0, on: $1)) }
            }
            hint(L("ui-costs-pick-hosts-hint"))
        }
    }

    private func vendor(_ form: CostForm) -> some View {
        SuggestInput(label: L("costs-column-vendor"), text: text(form.vendor) { .vendor(text: $0) }, suggestions: form.vendors,
                     suggestionsLabel: L("ui-costs-vendors"), identifier: "cost-vendor", error: problem(form, .vendor),
                     placeholder: form.vendorHint ?? "") { left(.vendor) }
    }

    private func amount(_ form: CostForm, showsLabel: Bool) -> some View {
        TextInput(label: form.amountLabel, text: text(form.amount) { .amount(text: $0) }, identifier: "cost-amount",
                  error: problem(form, .amount), showsLabel: showsLabel, showsError: showsLabel) { left(.amount) }
    }

    private func price(_ form: CostForm) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            LabeledField(title: form.amountLabel) {
                HStack(spacing: theme.spacing(1)) {
                    amount(form, showsLabel: false)
                    Dropdown(titleID: "ui-costs-price-currency", identifier: "cost-currency",
                             choices: form.currencies.map {
                                 Choice(value: $0.code ?? "", title: $0.title, identifier: "cost-currency-\($0.code ?? "")")
                             }, selected: form.currency, fills: true, displayTitle: form.currency) { edit(.currency(code: $0)) }
                        .frame(width: 2 * CGFloat(theme.metrics.h36) + theme.spacing(6))
                    Dropdown(titleID: "ui-costs-cycle", identifier: "cost-cycle",
                             choices: Self.cycles.map { Choice(value: $0.1, title: L($0.1), identifier: $0.1) },
                             selected: Self.cycles.first { $0.0 == form.cycle }?.1 ?? "", fills: true) { id in
                        if let cycle = Self.cycles.first(where: { $0.1 == id }) { edit(.cycle(cycle: cycle.0)) }
                    }
                    .frame(width: 4 * theme.spacing(6))
                }
            }
            if let error = problem(form, .amount) { ErrorText(text: error, role: .small).accessibilityIdentifier("cost-amount-error") }
            if form.cycle == .custom { every(form) }
        }
    }

    @ViewBuilder private func every(_ form: CostForm) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Text(L("ui-costs-every")).font(Font(theme.font(.body))).foregroundStyle(theme.color(.text)).fixedSize().accessibilityHidden(true)
            TextInput("ui-costs-every", text: text(form.every) { .every(text: $0) }, identifier: "cost-every", error: problem(form, .every),
                      showsLabel: false, showsError: false) { left(.every) }
                .frame(width: 2 * CGFloat(theme.metrics.h36))
            Dropdown(titleID: "ui-costs-unit", identifier: "cost-unit", choices: Self.units.map { Choice(value: $0.1, title: L($0.1), identifier: $0.1) },
                     selected: Self.units.first { $0.0 == form.unit }?.1 ?? "", fills: true) { id in
                if let unit = Self.units.first(where: { $0.1 == id }) { edit(.unit(unit: unit.0)) }
            }
            .frame(width: 2 * CGFloat(theme.metrics.h36) + theme.spacing(6))
            if let yearly = form.yearly { hint(yearly).accessibilityIdentifier("cost-yearly") }
        }
        if let error = problem(form, .every) { ErrorText(text: error, role: .small).accessibilityIdentifier("cost-every-error") }
    }

    @ViewBuilder private func due(_ form: CostForm, label: String) -> some View {
        if let due = form.due {
            DateInput(label: label, text: text(due) { .due(text: $0) }, identifier: "cost-due", error: problem(form, .due)) { left(.due) }
        }
    }

    private func source(_ form: CostForm) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            LabeledField(title: L("ui-costs-due")) {
                HStack(spacing: theme.spacing(1)) {
                    if let source = form.source {
                        SegControl(labelID: "ui-costs-source", choices: [
                            Choice(value: CostDueSource.registry, title: L("ui-costs-registry"), identifier: "cost-source-registry"),
                            Choice(value: .manual, title: L("ui-costs-by-hand"), identifier: "cost-source-manual"),
                        ], selected: source) { edit(.source(source: $0)) }
                        .fixedSize()
                    }
                    if let due = form.due {
                        if form.source == .registry {
                            Text(due).font(Font(theme.font(.numeric))).foregroundStyle(theme.color(.text)).textSelection(.enabled)
                                .padding(.leading, theme.spacing(0))
                                .accessibilityIdentifier("cost-published")
                        } else {
                            DateInput(label: L("ui-costs-due"), text: text(due) { .due(text: $0) }, identifier: "cost-due", error: problem(form, .due),
                                      showsLabel: false, showsError: false) { left(.due) }
                                .frame(width: 5 * theme.spacing(6))
                        }
                    }
                }
            }
            if let error = problem(form, .due) { ErrorText(text: error, role: .small).accessibilityIdentifier("cost-due-error") }
            if let note = form.dueNote { hint(note).accessibilityIdentifier("cost-due-note") }
        }
    }

    @ViewBuilder private func autoRenew(_ form: CostForm) -> some View {
        if let on = form.autoRenew {
            LabeledField(title: L("ui-costs-auto-renew")) {
                HStack(spacing: theme.spacing(1)) {
                    Toggle(L("ui-costs-auto-renew"), isOn: Binding(get: { on }, set: { edit(.autoRenew(on: $0)) }))
                        .toggleStyle(RokanToggle()).labelsHidden().accessibilityIdentifier("cost-auto-renew")
                    Text(L(on ? "ui-costs-on" : "ui-costs-off")).font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
                        .accessibilityHidden(true)
                }
                .frame(height: CGFloat(theme.metrics.h32))
            }
            .fixedSize()
            .frame(minWidth: 2 * CGFloat(theme.metrics.h56), alignment: .leading)
        }
    }

    private func notes(_ form: CostForm) -> some View {
        TextInput("ui-editor-notes", text: text(form.notes) { .notes(text: $0) }, identifier: "cost-notes-field", error: problem(form, .notes),
                  placeholder: L("ui-costs-optional")) { left(.notes) }
    }

    private func domains(_ form: CostForm) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            LabeledField(title: L("ui-cert-domains")) {
                TextArea(label: L("ui-cert-domains"), text: text(form.domains) { .domains(text: $0) }, identifier: "cost-domains", lines: 6, mono: true,
                         invalid: problem(form, .domains) != nil, hint: L("ui-costs-domains-hint")) { left(.domains) }
            }
            if let error = problem(form, .domains) { ErrorText(text: error, role: .small).accessibilityIdentifier("cost-domains-error") }
            hint(L("ui-costs-domains-hint"))
        }
    }

    private func results(_ form: CostForm) -> some View {
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return LabeledField(title: L("ui-costs-results")) {
            VStack(spacing: 0) {
                ForEach(form.results.indexed, id: \.element.name) { index, result in
                    row(result).overlay(alignment: .top) {
                        if index > 0 { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                    }
                }
            }
            .background(theme.color(.panel), in: shape)
            .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: CGFloat(theme.metrics.separator)).allowsHitTesting(false))
        }
    }

    private func row(_ result: CostResult) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Text(result.name).foregroundStyle(theme.color(.text)).truncationMode(.middle).rokanTooltip(result.name, when: .truncated)
                .frame(width: 7 * theme.spacing(5), alignment: .leading)
            Text(result.text.text).foregroundStyle(theme.color(result.text.tone.color)).rokanTooltip(result.text.text, when: .truncated)
                .frame(maxWidth: .infinity, alignment: .leading)
            if let due = result.due { Text(due).numeric().foregroundStyle(theme.color(.text)).fixedSize() }
            if let date = result.date {
                DateInput(label: "\(result.name) \(L("ui-costs-due"))", text: text(date) { .resultDate(name: result.name, text: $0) },
                          identifier: "cost-date-\(result.name)", showsLabel: false, showsError: false, compact: true) { left(.due) }
                    .frame(width: 5 * theme.spacing(5))
            }
            if result.busy { Spinner().accessibilityLabel(result.text.text) }
            if result.removable {
                IconButton(symbol: .x, label: L("ui-remove-named", ["name": result.name]), size: .inline,
                           action: { edit(.remove(name: result.name)) }, identifier: "cost-remove-\(result.name)")
            }
        }
        .font(Font(theme.font(.body)))
        .lineLimit(1)
        .padding(.leading, theme.spacing(2))
        .padding(.trailing, theme.spacing(result.date != nil || result.removable ? 0 : 2))
        .frame(minHeight: CGFloat(theme.metrics.h32))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("cost-result-\(result.name)")
    }

    private func hint(_ text: String) -> some View {
        Text(text).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).fixedSize(horizontal: false, vertical: true)
    }

    private func text(_ value: String, _ change: @escaping (String) -> CostFormChange) -> Binding<String> {
        Binding { value } set: { edit(change($0)) }
    }

    private func left(_ field: CostField) {
        edit(.left(field: field))
    }

    private func problem(_ form: CostForm, _ field: CostField) -> String? {
        form.problems.first { $0.field == field }?.text
    }
}
