// The dialog of the port forwards of a server, from the form to the result, and the question before a deletion. The core
// holds what is entered, decides on every stage and writes every text; a button without a text is not there. It belongs
// to the window and not to the management page, so leaving the page changes nothing. While servers are being changed only
// the core closes it. It keeps its last content while it leaves.
import RokanCore
import RokanKit
import SwiftUI

struct TunnelPresentation: ViewModifier {
    @Environment(AppModel.self) private var app

    func body(content: Content) -> some View {
        let tunnels = app.tunnels
        content
            .overlay { Scrim(shown: tunnels.form != nil) }
            .sheet(isPresented: Binding(get: { tunnels.form != nil }, set: { if !$0 { tunnels.update { $0.close() } } })) {
                ForwardDialog()
            }
    }
}

struct ForwardDialog: View {
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var last: TunnelForm?

    var body: some View {
        Group {
            if let form = app.tunnels.form ?? last {
                if case .question(let message, let tunnel) = form.stage {
                    question(form, message, tunnel)
                } else {
                    dialog(form)
                }
            }
        }
        .dropdownHost()
        .onChange(of: app.tunnels.form, initial: true) { _, form in if let form { last = form } }
    }

    private func close() {
        app.tunnels.update { $0.close() }
    }

    private func dialog(_ form: TunnelForm) -> some View {
        let running = if case .running = form.stage { true } else { false }
        return FormDialog(
            title: form.title, close: running ? nil : close, width: form.stage == .form ? .small : .compact, windowHeight: window.size.height
        ) {
            switch form.stage {
            case .form: ForwardFields(form: form)
            case .reading: ForwardReading(form: form)
            case .question: EmptyView()
            case .confirm(let sides, _):
                FactSections(sections: sides.map { side in
                    FactSection(title: side.title, facts: side.rows.map { Fact(label: $0.label, text: $0.text, note: $0.note) })
                }, labelWidth: 2 * CGFloat(settings.theme.metrics.h40))
            case .running(let steps, let slow): ForwardProgress(steps: steps, slow: slow)
            case .failed(let steps, let failure, let left): ForwardFailure(steps: steps, failure: failure, left: left)
            case .done(let title, let facts): ForwardResult(title: title, preview: form.preview, facts: facts)
            }
        } actions: {
            if case .confirm(_, let footer?) = form.stage {
                Text(footer).font(Font(settings.theme.font(.small))).foregroundStyle(settings.theme.color(.textTertiary))
                    .fixedSize(horizontal: false, vertical: true)
            }
            Spacer(minLength: 0)
            if let back = form.back {
                Button(back) { goBack(form.stage) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary)).fixedSize()
                    .accessibilityIdentifier("tunnel-back")
            }
            if case .running(_, let slow?) = form.stage {
                Button(slow.keepWaiting) { app.tunnels.update { $0.keepWaiting() } }
                    .buttonStyle(RokanButtonStyle(kind: .primary)).fixedSize()
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("tunnel-wait")
            }
            if let next = form.next {
                Button(next) { goOn(form.stage) }
                    .buttonStyle(RokanButtonStyle(kind: .primary)).fixedSize()
                    .keyboardShortcut(.defaultAction)
                    .disabled(form.stage == .form && !form.canContinue)
                    .accessibilityIdentifier("tunnel-next")
            }
        }
        .interactiveDismissDisabled(running)
    }

    private func goBack(_ stage: TunnelStage) {
        app.tunnels.update {
            switch stage {
            case .confirm: $0.back()
            case .running: $0.cancel()
            default: $0.close()
            }
        }
    }

    private func goOn(_ stage: TunnelStage) {
        app.tunnels.update {
            switch stage {
            case .form: if let jump = $0.next() { app.follow(jump) }
            case .confirm, .question: $0.start()
            case .reading, .failed: $0.retry()
            case .running, .done: $0.close()
            }
        }
    }

    private func question(_ form: TunnelForm, _ message: String, _ tunnel: TunnelBox?) -> some View {
        ConfirmDialog(
            title: form.title, description: message, action: form.next ?? "", danger: true, identifier: "tunnel-delete", cancelTitle: form.back,
            detail: tunnel.map { box in
                AnyView(Checkbox(isOn: Binding { box.on } set: { on in app.tunnels.update { $0.edit(change: .withTunnel(on: on)) } },
                                 label: box.title, identifier: "tunnel-delete-too", note: box.text))
            },
            windowHeight: window.size.height, cancel: close
        ) { goOn(form.stage) }
    }
}

struct TunnelPreview: View {
    let text: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Text(verbatim: text).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textEmphasis)).textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(0))
            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h32), alignment: .leading)
            .background(theme.color(.background), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            .accessibilityIdentifier("tunnel-preview")
    }
}
