// Startup and vault recovery screens. Reset requires confirmation. Keep recovery words available for
// correction but consume both password fields on every submission. A missing vault key still permits backup
// restore with recovery words. The keychain wait sits at the bottom of the window because the macOS prompt it
// explains covers the middle of the screen. An empty action error marks failure when the page already gives the reason.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class RecoveryForm {
    let words = SecretBuffer()
    let newPassword = SecretBuffer()
    let repeated = SecretBuffer()
    private(set) var problem: String?

    func recover(_ model: AppModel) {
        guard model.pending == nil else { return }
        let (new, again) = (newPassword.take(), repeated.take())
        guard passwordProblem(required: false, empty: new == nil, matches: new == again) == nil else {
            problem = L("ui-lock-password-mismatch")
            return
        }
        problem = nil
        model.recover(words: words.value, password: new)
    }

    func clear() {
        [words, newPassword, repeated].forEach { $0.clear() }
        problem = nil
    }
}

struct BootView: View {
    let model: AppModel
    let problem: BootState?
    var waiting = false
    let quit: @MainActor () -> Void
    let confirm: @MainActor (String) async -> Bool
    @Environment(SettingsStore.self) private var settings
    @State private var spinning = false
    @State private var form = RecoveryForm()

    static func reason(_ failure: String?, message: String) -> String? {
        failure == message ? "" : failure
    }

    private func failure(_ action: BootAction, message: String) -> String? {
        Self.reason(model.failure?.action == action ? model.failure?.message : nil, message: message)
    }

    var body: some View {
        let theme = settings.theme
        Group {
            if waiting || problem != nil {
                GeometryReader { area in
                    ScrollView {
                        page
                            .frame(maxWidth: 420 * CGFloat(theme.metrics.scale), alignment: .leading)
                            .padding(.vertical, theme.spacing(3))
                            .padding(.bottom, CGFloat(theme.metrics.h48))
                            .frame(maxWidth: .infinity, minHeight: area.size.height, alignment: waiting ? .bottom : .center)
                    }
                    .scrollBounceBehavior(.basedOnSize)
                }
                .onDisappear { form.clear() }
            } else {
                HStack(spacing: theme.spacing(2)) {
                    Group {
                        if spinning { Spinner() } else { Color.clear }
                    }
                    .frame(width: CGFloat(theme.metrics.icon), height: CGFloat(theme.metrics.icon))
                    Text(L("ui-boot-starting"))
                        .accessibilityIdentifier("boot-starting")
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                }
                .task {
                    let start = ContinuousClock.now
                    try? await Task.sleep(for: .milliseconds(300))
                    guard !Task.isCancelled else { return }
                    spinning = ActionButton.showsSpinner(busyFor: .now - start)
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var page: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(3)) {
            switch problem {
            case .keyStoreDenied(let message):
                heading(.key, "ui-boot-denied-title", L("ui-boot-denied-note"))
                steps("ui-boot-denied-retry", "ui-boot-denied-allow")
                retryRow(message)
            case .keyStoreUnavailable(let message, let code):
                heading(.warning, "ui-boot-unavailable-title", L("ui-boot-unavailable-note"))
                steps("ui-boot-unavailable-unlock", "ui-boot-unavailable-restart")
                if let code {
                    Text(L("ui-boot-system-code", ["code": code]))
                        .font(.system(size: CGFloat(theme.metrics.caption), design: .monospaced))
                        .foregroundStyle(theme.color(.textTertiary))
                        .accessibilityIdentifier("boot-code")
                } else if message == L("error-keystore-unconfirmed") {
                    Text(message).accessibilityIdentifier("boot-unconfirmed")
                }
                retryRow(message)
            case .rootMissing(let message, let recoverable):
                heading(recoverable ? .key : .warning, "ui-boot-missing-title",
                        L(recoverable ? "ui-boot-recover-note" : "ui-boot-missing-note"))
                if recoverable {
                    recoveryFields
                } else {
                    steps("ui-boot-missing-restore", "ui-boot-missing-reset")
                }
                HStack(spacing: theme.spacing(1)) {
                    Group {
                        RestoreBackupButton(identifier: "boot-restore")
                        CloudRestoreButton().labelStyle(.titleOnly)
                    }
                    .disabled(model.pending != nil)
                    if recoverable { reset(message) }
                }
                .buttonStyle(RokanButtonStyle(kind: recoverable ? .text : .secondary, size: recoverable ? .compact : .regular))
                HStack(spacing: theme.spacing(1)) {
                    if !recoverable { reset(message).buttonStyle(RokanButtonStyle(kind: .danger)) }
                    Spacer()
                    quitButton
                    if recoverable {
                        ActionButton("ui-boot-recover", icon: nil, identifier: "boot-recover", busy: model.pending == .recover,
                                     error: failure(.recover, message: message)) {
                            form.recover(model)
                        }
                        .buttonStyle(RokanButtonStyle(kind: .primary))
                        .keyboardShortcut(.defaultAction)
                    }
                }
                .padding(.top, theme.spacing(0))
            case .dataDirInUse:
                heading(.appWindow, "ui-boot-running-title", L("ui-boot-running-note"))
                retryRow(L("error-data-dir-locked"))
            case .needsRestart:
                heading(.arrowClockwise, "ui-root-change-restart-title", L("ui-boot-restart-note"))
                Button(L("ui-quit"), action: quit)
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("restore-quit")
                    .frame(maxWidth: .infinity, alignment: .trailing)
                    .padding(.top, theme.spacing(0))
            case .failed(let message):
                heading(.warning, "ui-boot-failed-title", message)
                steps("ui-boot-failed-retry", "ui-boot-failed-contact")
                retryRow(message)
            case nil where waiting:
                heading(.key, "ui-boot-denied-title", L("ui-boot-waiting-note"))
                steps("ui-boot-denied-allow")
            case nil, .starting, .ready, .passwordNeeded:
                EmptyView()
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.textSecondary))
    }

    @ViewBuilder private func heading(_ icon: Icon, _ title: String, _ message: String) -> some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(2)) {
            Image(icon: icon)
                .glyph(CGFloat(theme.metrics.icon) * 2)
                .frame(height: CGFloat(theme.metrics.h40))
                .accessibilityHidden(true)
            Text(L(title))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier(problem == .needsRestart ? "restore-pending-title" : "boot-title")
        }
        .frame(maxWidth: .infinity)
        let paragraph = Text(message)
            .lineSpacing(theme.spacing(0))
            .fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("boot-message")
        if case .failed = problem {
            paragraph.textSelection(.enabled)
        } else {
            paragraph
        }
    }

    private func steps(_ ids: String...) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(0)) {
            ForEach(ids.indices, id: \.self) { index in
                HStack(alignment: .firstTextBaseline, spacing: theme.spacing(0)) {
                    if ids.count > 1 { Text("\(index + 1).") }
                    Text(L(ids[index]))
                        .lineSpacing(theme.spacing(0))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("boot-step-\(index + 1)")
            }
        }
    }

    @ViewBuilder private var recoveryFields: some View {
        RecoveryWordsField(words: form.words, identifier: "boot-words")
        TextInput("ui-boot-recover-password", text: Bindable(form.newPassword).value, identifier: "boot-new-password",
                  secure: true, placeholder: L("ui-boot-recover-password"))
        TextInput("ui-boot-repeat-password", text: Bindable(form.repeated).value, identifier: "boot-repeat-password",
                  secure: true, placeholder: L("ui-boot-repeat-password"))
        if let problem = form.problem {
            ErrorText(text: problem)
                .accessibilityIdentifier("boot-recover-problem")
        }
    }

    private var quitButton: some View {
        Button(L("ui-quit"), action: quit)
            .buttonStyle(RokanButtonStyle(kind: .text))
            .accessibilityIdentifier("boot-quit")
    }

    private func reset(_ message: String) -> some View {
        ActionButton("ui-boot-reset", icon: nil, identifier: "boot-reset", role: .destructive, busy: model.pending == .reset,
                     error: failure(.reset, message: message)) {
            model.requestReset(confirm: confirm)
        }
    }

    private func retryRow(_ message: String) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(1)) {
            Spacer()
            quitButton
            ActionButton("ui-retry", icon: nil, identifier: "boot-retry", busy: model.pending == .retry,
                         error: failure(.retry, message: message)) {
                model.retry()
            }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .keyboardShortcut(.defaultAction)
        }
        .padding(.top, theme.spacing(0))
    }
}
