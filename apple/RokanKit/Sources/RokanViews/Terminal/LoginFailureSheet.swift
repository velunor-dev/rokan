// SSH authentication failure carries method names, not a free-form reason. Keep the server's
// sanitized banner and wire names distinct from the client's error.
import RokanCore
import RokanKit
import SwiftUI

struct LoginFailureSheet: View {
    let session: SessionView
    let failure: LoginFailure
    @Environment(SettingsStore.self) private var settings
    let store: SessionsStore
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.dismiss) private var dismiss
    @State private var problem: String?
    @State private var missingPassword = false

    static func methods(_ names: [String]) -> String {
        names.map { name in
            switch name {
            case "password": L("ui-auth-password")
            case "publickey": L("ui-editor-auth-key")
            case "keyboard-interactive": L("ui-auth-keyboard")
            default: name
            }
        }.joined(separator: L("list-separator"))
    }

    var body: some View {
        let theme = settings.theme
        FormDialog(title: L("ui-host-login-failed"), close: { dismiss() }) {
            if case .failed(let reason) = session.status {
                Text(reason).fixedSize(horizontal: false, vertical: true)
            }
            if missingPassword { Text(L("ui-login-no-password")) }
            VStack(alignment: .leading, spacing: theme.spacing(2)) {
                row("ui-login-address", failure.address)
                row("ui-login-attempted", Self.methods(failure.attempted))
                row("ui-login-available", Self.methods(failure.remaining))
                row("ui-login-server", failure.banner ?? L("ui-login-no-banner"))
            }
            .padding(theme.spacing(3))
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            DisclosureGroup(L("ui-login-raw")) {
                Text(failure.raw).font(Font(theme.font(.mono))).textSelection(.enabled)
            }
            if let problem { ErrorText(text: problem) }
        } actions: {
            Button { pasteboard.copy(failure.raw) } label: { Label(L("ui-login-copy"), icon: .copy) }
                .buttonStyle(RokanButtonStyle(kind: .text))
            Spacer()
            Button(L("ui-close")) { dismiss() }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            EditConnectionButton(connection: failure.connection, problem: $problem) { dismiss() }
            .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
        }
        .task(id: session.generation) {
            missingPassword = await store.sessions.loginPasswordMissing(session: session.id, generation: session.generation)
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
    }

    private func row(_ key: String, _ value: String) -> some View {
        HStack(alignment: .firstTextBaseline) {
            Text(L(key)).foregroundStyle(settings.theme.color(.textSecondary))
            Spacer()
            Text(value.isEmpty ? "—" : value).lineLimit(3).rokanTooltip(value, when: .multiline).textSelection(.enabled)
        }
    }
}

struct EditConnectionButton: View {
    let connection: String
    @Binding var problem: String?
    let close: () -> Void
    @Environment(EditorStore.self) private var editor
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app

    var body: some View {
        Button(L("ui-host-login-edit")) {
            let lock = app.lockGeneration
            Task {
                let result = await editor.open(id: connection, group: nil)
                guard app.lockGeneration == lock else { return }
                if case .failure(let error) = result {
                    problem = error.message
                } else {
                    close()
                    window.sheet = .editor
                }
            }
        }
    }
}
