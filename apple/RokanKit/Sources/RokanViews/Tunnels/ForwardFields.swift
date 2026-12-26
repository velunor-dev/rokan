// What is entered for a forward. The core says which fields there are. Notes on choices that share a control stand below
// it, once each.
import RokanCore
import RokanKit
import SwiftUI

struct ForwardFields: View {
    let form: TunnelForm
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let labels = form.labels
        let far = form.target == .host
        segments("ui-sec-target", labels.target, form.targets, "tunnel-target")
        if far {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    LabeledField(title: labels.host) {
                        picker("ui-forward-target-host", "tunnel-host", form.hosts.enumerated().map { index, host in
                            Choice(value: host.change.id, title: host.text, identifier: "tunnel-host-\(index)", enabled: host.enabled,
                                   dot: host.note == nil ? .filled(.statusOk) : .hollow(.textTertiary), detail: host.note)
                        }, of: form.hosts.map(\.change), selected: selected(form.hosts))
                    }
                    problem(.host)
                    ForwardHostState(form: form)
                }
                segments("ui-transfers-protocol", labels.protocol, form.protocols, "tunnel-protocol")
            }
        } else {
            segments("ui-transfers-protocol", labels.protocol, form.protocols, "tunnel-protocol")
            ForwardHostState(form: form)
        }
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            input(labels.port, form.port, .port, "tunnel-port") { .port(text: $0) }.frame(width: narrow)
            input(labels.source, form.source, .source, "tunnel-source", placeholder: labels.anySource) { .source(text: $0) }
        }
        if far { service } else {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                if form.target == .address { input(labels.address, form.address, .address, "tunnel-address") { .address(text: $0) } }
                input(labels.toPort, form.toPort, .toPort, "tunnel-to-port") { .toPort(text: $0) }.frame(width: narrow)
            }
            if let note = form.note { hint(note) }
        }
        if let preview = form.preview { TunnelPreview(text: preview) }
        if let error = form.error {
            ErrorText(text: error, role: .small).fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("tunnel-error")
        }
    }

    private var narrow: CGFloat { 4 * CGFloat(theme.metrics.h32) + theme.spacing(5) }

    @ViewBuilder private var service: some View {
        let labels = form.labels
        LabeledField(title: labels.service) {
            picker("tunnel-label-service-unknown", "tunnel-service", form.services.enumerated().map { index, row in
                Choice(value: row.change.id, title: row.name, identifier: "tunnel-service-\(index)", code: row.port, detail: row.address)
            }, of: form.services.map(\.change), selected: form.services.first(where: \.selected)?.change, placeholder: form.service)
            .accessibilityLabel(labels.service)
        }
        if !form.vias.isEmpty {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                LabeledField(title: labels.via) {
                    OptionList(labelID: "tunnel-label-via", choices: choices(form.vias, "tunnel-via", note: \.detail), selected: selected(form.vias), pick: edit)
                }
                problem(.via)
                if let note = form.note { hint(note) }
            }
        }
        if !form.transports.isEmpty || !form.ways.isEmpty {
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                if !form.transports.isEmpty { segments("tunnel-label-transport", labels.transport, form.transports, "tunnel-transport") }
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    if !form.ways.isEmpty {
                        LabeledField(title: labels.way) {
                            picker("tunnel-label-way", "tunnel-way", form.ways.enumerated().map { index, way in
                                Choice(value: way.change.id, title: way.text, identifier: "tunnel-way-\(index)", enabled: way.enabled)
                            }, of: form.ways.map(\.change), selected: selected(form.ways))
                        }
                    }
                    problem(.way)
                    if let note = form.wayNote { hint(note) }
                }
            }
        }
    }

    private func edit(_ change: TunnelChange?) {
        if let change { app.tunnels.update { $0.edit(change: change) } }
    }

    private func selected(_ options: [TunnelChoice]) -> TunnelChange? {
        options.first(where: \.selected)?.change
    }

    private func choices(
        _ options: [TunnelChoice], _ identifier: String, note: WritableKeyPath<Choice<TunnelChange?>, String?>
    ) -> [Choice<TunnelChange?>] {
        options.enumerated().map { index, option in
            var choice = Choice<TunnelChange?>(value: option.change, title: option.text, identifier: "\(identifier)-\(index)", enabled: option.enabled)
            choice[keyPath: note] = option.note
            return choice
        }
    }

    private func segments(_ labelID: String, _ title: String, _ options: [TunnelChoice], _ identifier: String) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            LabeledField(title: title) {
                SegControl(labelID: labelID, choices: choices(options, identifier, note: \.help), selected: selected(options), pick: edit).fixedSize()
            }
            ForEach(Set(options.compactMap(\.note)).sorted(), id: \.self, content: hint)
        }
    }

    private func picker(
        _ titleID: String, _ identifier: String, _ choices: [Choice<String>], of changes: [TunnelChange], selected: TunnelChange?,
        placeholder: String = "—"
    ) -> some View {
        Dropdown(titleID: titleID, identifier: identifier, choices: choices, selected: selected?.id ?? "", fills: true, detailed: true,
                 displayTitle: selected == nil ? placeholder : nil) { id in edit(changes.first { $0.id == id }) }
            .disabled(changes.isEmpty)
            .opacity(changes.isEmpty ? Double(theme.metrics.disabledOpacity) : 1)
    }

    private func input(
        _ label: String, _ text: String, _ field: TunnelField, _ identifier: String, placeholder: String = "", change: @escaping (String) -> TunnelChange
    ) -> some View {
        TextInput(label: label, text: Binding { text } set: { edit(change($0)) }, identifier: identifier, mono: true,
                  error: form.problems.first { $0.field == field }?.text, placeholder: placeholder)
    }

    @ViewBuilder private func problem(_ field: TunnelField) -> some View {
        if let problem = form.problems.first(where: { $0.field == field }) {
            ErrorText(text: problem.text, role: .small).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func hint(_ text: String) -> some View {
        Text(verbatim: text).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .fixedSize(horizontal: false, vertical: true)
    }
}

private extension TunnelChange {
    var id: String {
        switch self {
        case .host(let connection): connection
        case .service(let address, let port): "\(address ?? "") \(port)"
        case .way(.auto): "auto"
        case .way(.entry): "entry"
        case .way(.target): "target"
        default: ""
        }
    }
}

struct ForwardReading: View {
    let form: TunnelForm

    var body: some View {
        ForwardHostState(form: form)
        if let error = form.error { ErrorText(text: error).fixedSize(horizontal: false, vertical: true) }
    }
}

private struct ForwardHostState: View {
    let form: TunnelForm
    @Environment(AppModel.self) private var app
    @Environment(SessionsStore.self) private var sessions
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Group {
            if let missing = form.missing {
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.statusWarn)).accessibilityHidden(true)
                    Text(verbatim: missing.hint ?? missing.text).fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityIdentifier("tunnel-missing")
                    if let action = missing.action, let title = missing.actionText {
                        Button { perform(action, on: missing.connection) } label: {
                            if missing.installing { Spinner() }
                            Text(verbatim: title)
                        }
                        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).fixedSize()
                        .disabled(missing.installing)
                        .accessibilityIdentifier("tunnel-missing-action")
                    }
                }
                if let failure = missing.failure { ErrorText(text: failure, role: .small).fixedSize(horizontal: false, vertical: true) }
            } else if let reading = form.reading {
                HStack(spacing: theme.spacing(1)) {
                    Spinner()
                    Text(verbatim: reading)
                }
            }
        }
        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
    }

    private func perform(_ action: TunnelAction, on connection: String) {
        switch action {
        case .connect: sessions.connect(connection: connection)
        case .installAgent, .updateAgent: app.tunnels.installAgent(connection)
        case .retry: app.tunnels.update { $0.retry() }
        }
    }
}
