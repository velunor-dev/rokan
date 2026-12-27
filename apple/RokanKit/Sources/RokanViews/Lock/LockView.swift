// Lock screen and shared recovery input. Replace the shell entirely to remove sensitive content from the
// accessibility tree too. Report waiting connections only as a count because reauthentication waits for unlock.
//
// Consume passwords on submission even when validation fails. Keep recovery words available for correction and
// clear buffers on exit. See SealedEditor for export restrictions. Bound file input and reject late reads across
// lock generations or changes to RestoreFlow.wordsTicket.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class LockModel {
    let password = SecretBuffer()
    let words = SecretBuffer()
    let newPassword = SecretBuffer()
    let repeated = SecretBuffer()
    var forgot = false
    private(set) var problem: String?

    static func waiting(sessions: [SessionView], forwards: [ForwardRow]) -> String? {
        let dropped = waitingSessions(sessions: sessions) + waitingForwards(rows: forwards)
        return dropped > 0 ? labelCount(id: "ui-lock-waiting-n", n: dropped) : nil
    }

    func unlock(_ app: AppModel) {
        guard !app.lock.unlocking, !app.lock.waiting, let password = password.take() else { return }
        Task { await app.unlock(password: password) }
    }

    func reset(_ app: AppModel) {
        guard !app.lock.unlocking else { return }
        let (new, again) = (newPassword.take(), repeated.take())
        if let issue = passwordProblem(required: true, empty: new == nil, matches: new == again) {
            problem = L(issue == .empty ? "ui-lock-password-empty" : "ui-lock-password-mismatch")
            return
        }
        guard let new else { return }
        problem = nil
        let words = words.value
        Task { await app.resetPassword(words: words, newPassword: new) }
    }

    func show(forgot: Bool) {
        clear()
        self.forgot = forgot
    }

    func clear() {
        [password, words, newPassword, repeated].forEach { $0.clear() }
        problem = nil
    }
}

struct LockPage: View {
    let model: AppModel
    @Environment(SettingsStore.self) private var settings
    @Environment(SessionsStore.self) private var sessions
    @Environment(ForwardsStore.self) private var forwards
    @Environment(ActivityStore.self) private var activity
    @State private var lock = LockModel()
    @FocusState private var focused: Bool
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        VStack(alignment: lock.forgot ? .leading : .center, spacing: theme.spacing(3)) {
            VStack(spacing: theme.spacing(2)) {
                Image(icon: .lock)
                    .glyph(CGFloat(theme.metrics.icon) * 1.5)
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityHidden(true)
                Text(L(lock.forgot ? "ui-lock-reset-title" : "ui-lock-title"))
                    .font(Font(theme.font(.title)).weight(.semibold))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityIdentifier("lock-title")
            }
            .frame(maxWidth: lock.forgot ? .infinity : nil)
            if lock.forgot { resetForm } else { unlockForm }
            if !lock.forgot { alert(lock.problem, identifier: "lock-problem") }
            alert(model.lock.passwordNote, identifier: "lock-note")
        }
        .defaultFocus($focused, true)
        .multilineTextAlignment(lock.forgot ? .leading : .center)
        .frame(maxWidth: CGFloat(theme.metrics.minWindowWidth) / 2, alignment: lock.forgot ? .leading : .center)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .overlay(alignment: .bottom) {
            HStack(spacing: theme.spacing(3)) {
                Text(L("ui-status-sessions", ["n": String(sessions.snapshot.sessions.count)]))
                Text(L("ui-status-forwards", ["n": String(forwards.snapshot.running)]))
                Text(labelCount(id: "ui-lock-notifications", n: activity.snapshot.unreadAlerts))
            }
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            .frame(maxWidth: .infinity).frame(height: CGFloat(theme.metrics.h24))
            .background(theme.color(.panel))
            .accessibilityIdentifier("lock-counts")
        }
        .onDisappear { lock.clear() }
    }

    @ViewBuilder private func alert(_ text: String?, identifier: String) -> some View {
        if let text {
            ErrorText(text: text)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier(identifier)
        }
    }

    private var unlockForm: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return VStack(spacing: theme.spacing(2)) {
            HStack(spacing: theme.spacing(1)) {
                SecureField(
                    L("ui-security-password"), text: Bindable(lock.password).value,
                    prompt: Text(L("ui-security-password")).foregroundStyle(theme.color(.textTertiary))
                )
                .textFieldStyle(.plain)
                .multilineTextAlignment(.leading)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.text))
                .focused($focused)
                .task {
                    await Task.yield()
                    focused = true
                }
                .accessibilityIdentifier("lock-password")
                .padding(.horizontal, theme.spacing(2))
                .frame(width: CGFloat(theme.metrics.detailWidth) * 0.75, height: CGFloat(theme.metrics.h32))
                .background(theme.color(.field), in: shape)
                .overlay(
                    shape.strokeBorder(
                        theme.color(model.lock.error != nil ? .statusAlert : focused && FocusVisible.shared.shown ? .statusInfo : .border), lineWidth: CGFloat(theme.metrics.separator) / displayScale
                    )
                )
                ActionButton("ui-lock-unlock", icon: nil, identifier: "lock-unlock", busy: model.lock.unlocking, error: nil) {
                    lock.unlock(model)
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(RokanButtonStyle(kind: .primary))
                .disabled(model.lock.waiting)
            }
            alert(model.lock.error, identifier: "lock-error")
            if let waiting = LockModel.waiting(sessions: sessions.snapshot.sessions, forwards: forwards.snapshot.allRows) {
                Text(waiting)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("lock-waiting")
            }
            Button(L("ui-lock-forgot")) { lock.show(forgot: true) }
                .buttonStyle(RokanButtonStyle(kind: .text))
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary))
                .padding(.horizontal, theme.spacing(2))
                .frame(minHeight: CGFloat(theme.metrics.h32))
                .contentShape(Rectangle())
                .accessibilityIdentifier("lock-forgot")
        }
    }

    private var resetForm: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(3)) {
            RecoveryWordsField(words: lock.words, identifier: "lock-words", error: model.lock.error)
            TextInput("ui-lock-new-password", text: Bindable(lock.newPassword).value, identifier: "lock-new-password", secure: true,
                      error: lock.problem == L("ui-lock-password-empty") ? lock.problem : nil, placeholder: L("ui-lock-new-password"))
            TextInput("ui-lock-repeat-password", text: Bindable(lock.repeated).value, identifier: "lock-repeat-password", secure: true,
                      error: lock.problem == L("ui-lock-password-mismatch") ? lock.problem : nil, placeholder: L("ui-lock-repeat-password"))
            HStack(spacing: theme.spacing(2)) {
                Button(L("ui-lock-back")) { lock.show(forgot: false) }
                    .keyboardShortcut(.cancelAction)
                    .font(Font(theme.font(.body)))
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .accessibilityIdentifier("lock-back")
                Spacer()
                ActionButton("ui-lock-reset", icon: nil, identifier: "lock-reset", busy: model.lock.unlocking, error: nil) {
                    lock.reset(model)
                }
                .buttonStyle(RokanButtonStyle(kind: .primary))
                .keyboardShortcut(.defaultAction)
            }
        }
    }
}

struct RecoveryWordsField: View {
    let words: SecretBuffer
    let identifier: String
    var flow: RestoreFlow?
    var error: String?
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings
    @Environment(\.filePicker) private var picker

    static func read(_ path: String) async -> String? {
        await Task.detached { readRecoveryWords(path: path) }.value
    }

    @discardableResult static func readFile(
        into words: SecretBuffer, picker: any FilePicker, model: AppModel, flow: RestoreFlow? = nil,
        read: @escaping @MainActor (String) async -> String? = read
    ) -> Task<Void, Never> {
        let (lock, ticket) = (model.lockGeneration, flow?.wordsTicket)
        return Task {
            guard flow == nil || ticket != nil, let path = await picker.pick(directory: false, types: []),
                  let text = await read(path) else { return }
            model.syncLock()
            guard model.lockGeneration == lock, flow?.wordsTicket == ticket else { return }
            words.value = text
        }
    }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack {
                Text(L("ui-lock-recovery-words"))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityHidden(true)
                Spacer()
                Button(L("ui-lock-read-file")) {
                    Self.readFile(into: words, picker: picker, model: model, flow: flow)
                }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                .accessibilityIdentifier("\(identifier)-file")
            }
            CommandField(text: words.value, placeholder: L("ui-lock-recovery-words"), identifier: identifier,
                         focusOnAppear: true, mono: true, sealed: true) { words.value = $0 }
                .overlay {
                    if error != nil {
                        RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                            .strokeBorder(theme.color(.statusAlert), lineWidth: CGFloat(theme.metrics.separator))
                            .allowsHitTesting(false)
                    }
                }
            if let error { ErrorText(text: error) }
        }
    }
}
