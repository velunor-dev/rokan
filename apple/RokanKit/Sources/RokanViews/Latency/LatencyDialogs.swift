// The form of a target and the confirmation of mutual monitoring. The core holds what is entered, checks it and writes
// every text; a field tells it when it was left, only then its error appears. Both dialogs close when the core has
// nothing to show any more, after saving as well as after a lock, and keep their last content while they leave. While
// they write, nothing in them can be changed and only the core closes them.
import RokanCore
import RokanKit
import SwiftUI

struct LatencyPresentation: ViewModifier {
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window

    func body(content: Content) -> some View {
        let latency = app.latency
        content
            .overlay { Scrim(shown: latency.form != nil || latency.mutual != nil) }
            .sheet(isPresented: Binding(get: { latency.form != nil }, set: { if !$0 { latency.update { $0.closeForm() } } })) {
                LatencyFormSheet()
            }
            .sheet(isPresented: Binding(get: { latency.mutual != nil }, set: { if !$0 { latency.update { $0.closeMutual() } } })) {
                LatencyMutualSheet()
            }
            .onChange(of: latency.mutual?.done) { _, done in
                guard let done else { return }
                latency.update { $0.closeMutual() }
                window.toasts.show(done)
            }
    }
}

struct LatencyFormSheet: View {
    private static let typed = "address"

    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var last: LatencyForm?

    var body: some View {
        Group {
            if let form = app.latency.form ?? last { dialog(form) }
        }
        .dropdownHost()
        .onChange(of: app.latency.form, initial: true) { _, form in if let form { last = form } }
    }

    private func edit(_ change: LatencyFormChange) {
        app.latency.update { $0.editForm(change: change) }
    }

    private func close() {
        app.latency.update { $0.closeForm() }
    }

    private func dialog(_ form: LatencyForm) -> some View {
        let theme = settings.theme
        return FormDialog(title: form.title, subtitle: form.start, close: close, width: .compact, windowHeight: window.size.height) {
            target(form)
            method(form)
            alerts(form)
            if let error = form.error {
                HStack(spacing: theme.spacing(1)) {
                    ErrorText(text: error, role: .small).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("latency-form-error")
                    if form.canReload {
                        Button(L("manage-reload")) { app.latency.update { $0.reloadForm() } }
                            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                            .accessibilityIdentifier("latency-form-reload")
                    }
                }
            }
        } actions: {
            Button(L("ui-cancel"), action: close)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("latency-form-cancel")
            Button { app.latency.update { $0.saveForm() } } label: {
                if form.saving { Spinner() }
                Text(form.save)
            }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .keyboardShortcut(.defaultAction)
            .disabled(!form.canSave)
            .accessibilityIdentifier("latency-form-save")
        }
        .disabled(form.saving).interactiveDismissDisabled(form.saving)
    }

    @ViewBuilder private func target(_ form: LatencyForm) -> some View {
        let labels = form.labels
        let hosts = form.hosts.map { host in
            Choice(value: host.connection, title: host.name, identifier: "latency-host-\(host.connection)",
                   dot: host.connected ? .filled(.statusOk) : .hollow(.textTertiary),
                   spoken: L(host.connected ? "ui-host-status-connected" : "ui-host-status-idle"))
        }
        let address = form.typed
            ? Choice(value: Self.typed, title: labels.typed, identifier: "latency-host-address", leadingIcon: .globe)
            : Choice(value: Self.typed, title: labels.typeAddress, identifier: "latency-host-address", actionIcon: .globe)
        field(form, .target) {
            LabeledField(title: labels.target) {
                Dropdown(titleID: "latency-target", identifier: "latency-target", choices: hosts + [address],
                         selected: form.typed ? Self.typed : form.chosen ?? "", fills: true,
                         displayTitle: form.typed || form.chosen != nil ? nil : labels.choose) { value in
                    edit(value == Self.typed ? .type : .choose(connection: value))
                }
            }
        }
        if form.typed {
            field(form, .address) {
                TextInput(label: labels.address, text: Binding { form.address } set: { edit(.address(text: $0)) }, identifier: "latency-address",
                          mono: true, error: problem(form, .address), focusOnAppear: true) { edit(.left(field: .address)) }
            }
            TextInput(label: labels.name, text: Binding { form.name } set: { edit(.name(text: $0)) }, identifier: "latency-name",
                      placeholder: labels.optional)
        }
    }

    @ViewBuilder private func method(_ form: LatencyForm) -> some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                LabeledField(title: form.labels.method) {
                    SegControl(labelID: "latency-form-method", choices: [
                        Choice(value: false, title: "ICMP", identifier: "latency-icmp"), Choice(value: true, title: "TCP", identifier: "latency-tcp"),
                    ], selected: form.tcp) { edit(.tcp(on: $0)) }
                    .fixedSize()
                }
                if form.tcp {
                    TextInput(label: form.labels.port, text: Binding { form.port } set: { edit(.port(text: $0)) }, identifier: "latency-port",
                              mono: true, error: problem(form, .port)) { edit(.left(field: .port)) }
                        .frame(width: 6 * theme.spacing(5))
                }
            }
            if let changed = form.changed, changed.field == .method || changed.field == .port { note(changed.text, icon: .warning, color: .statusWarn) }
            if let ssh = form.sshNote { note(ssh, icon: .info, color: .textSecondary).accessibilityIdentifier("latency-form-ssh") }
        }
    }

    private func alerts(_ form: LatencyForm) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(0)) {
            Text(form.labels.alerts).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            limit(form.labels.loss, on: form.alertLoss, text: form.loss, unit: "%", error: problem(form, .loss), identifier: "latency-alert-loss") {
                edit(.alertLoss(on: $0))
            } type: { edit(.loss(text: $0)) } leave: { edit(.left(field: .loss)) }
            limit(form.labels.delay, on: form.alertDelay, text: form.delay, unit: form.labels.ms,
                  error: problem(form, .delay), identifier: "latency-alert-delay") {
                edit(.alertDelay(on: $0))
            } type: { edit(.delay(text: $0)) } leave: { edit(.left(field: .delay)) }
            Text(form.alertNote).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    @ViewBuilder private func limit(
        _ label: String, on: Bool, text: String, unit: String, error: String?, identifier: String,
        toggle: @escaping @MainActor (Bool) -> Void, type: @escaping @MainActor (String) -> Void, leave: @escaping @MainActor () -> Void
    ) -> some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Checkbox(isOn: Binding(get: { on }, set: toggle), label: label, identifier: identifier)
            TextInput(label: "\(label) (\(unit))", text: Binding(get: { text }, set: type), identifier: "\(identifier)-limit", error: error,
                      showsLabel: false, showsError: false, commit: leave)
                .multilineTextAlignment(.trailing)
                .frame(width: 2 * CGFloat(theme.metrics.h32))
                .disabled(!on)
                .opacity(on ? 1 : Double(theme.metrics.disabledOpacity))
            Text(verbatim: unit).font(Font(theme.font(.body))).foregroundStyle(theme.color(.text)).accessibilityHidden(true)
        }
        if let error {
            ErrorText(text: error, role: .small).padding(.leading, theme.spacing(6)).accessibilityIdentifier("\(identifier)-error")
        }
    }

    private func field(_ form: LatencyForm, _ field: LatencyField, @ViewBuilder _ content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: settings.theme.spacing(1)) {
            content()
            if field == .target, let error = problem(form, .target) { ErrorText(text: error, role: .small).accessibilityIdentifier("latency-target-error") }
            if let changed = form.changed, changed.field == field { note(changed.text, icon: .warning, color: .statusWarn) }
        }
    }

    private func problem(_ form: LatencyForm, _ field: LatencyField) -> String? {
        form.problems.first { $0.field == field }?.text
    }

    private func note(_ text: String, icon: Icon, color: ThemeColorName) -> some View {
        let theme = settings.theme
        return HStack(alignment: .top, spacing: theme.spacing(1)) {
            Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
            Text(text).fixedSize(horizontal: false, vertical: true)
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(color))
    }
}

struct LatencyMutualSheet: View {
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @State private var last: LatencyMutual?

    var body: some View {
        Group {
            if let mutual = app.latency.mutual ?? last {
                ConfirmDialog(
                    title: mutual.title, description: mutual.reading ?? ([mutual.summary] + mutual.reasons + [mutual.note]).joined(separator: "\n"),
                    action: mutual.start, danger: false, identifier: "latency-mutual", busy: mutual.busy, enabled: mutual.canStart,
                    detail: mutual.rows.isEmpty ? nil : AnyView(LatencyDirections(rows: mutual.rows)),
                    windowHeight: window.size.height
                ) {
                    if !mutual.busy { app.latency.update { $0.closeMutual() } }
                } confirm: {
                    app.latency.update { $0.startMutual() }
                }
                .disabled(mutual.busy).interactiveDismissDisabled(mutual.busy)
            }
        }
        .onChange(of: app.latency.mutual, initial: true) { _, mutual in if let mutual { last = mutual } }
    }
}

private extension LatencyDirection {
    var way: [String] { [from, to] }
}

private struct LatencyDirections: View {
    let rows: [LatencyDirection]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            ForEach(rows, id: \.way) { row in
                let quiet = row.state == .present || row.state == .skipped
                VStack(alignment: .leading, spacing: 0) {
                    HStack(spacing: theme.spacing(1)) {
                        Text(verbatim: row.text).lineLimit(1).truncationMode(.middle).rokanTooltip(row.text, when: .truncated)
                            .frame(maxWidth: .infinity, alignment: .leading)
                        Text(row.stateText).foregroundStyle(theme.color(row.state == .failed ? .textAlert : quiet ? .textTertiary : .text))
                    }
                    .frame(height: CGFloat(theme.metrics.h28))
                    if row.state == .failed, let reason = row.reason {
                        ErrorText(text: reason, role: .small).fixedSize(horizontal: false, vertical: true).padding(.bottom, theme.spacing(0))
                    }
                }
                .foregroundStyle(theme.color(quiet ? .textTertiary : .text))
                .accessibilityElement(children: .combine)
            }
        }
        .font(Font(theme.font(.small)))
        .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(0))
        .background(theme.color(.background), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
        .padding(.horizontal, -theme.spacing(1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("latency-directions")
    }
}
