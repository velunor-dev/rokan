// Bind recovery words to both the sheet presentation and lock generation. Closing the sheet cancels an
// unconfirmed master key change. Claim confirmation synchronously before starting the task. Once
// confirmed, keep the result separate from any retry of the backup mark. Clear secrets even on lock.
// QR and file share the same phrase, with a final newline in the file. Record backup against the displayed
// root ID and never make acknowledgement the default button. Return after reveal must not count as a backup.
//
// shortcut: the words reach Swift as a String through UniFFI and cannot be wiped, the same threat model as the core's
// copies; move to a wiped buffer together with SecretBuffer.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class RecoveryKeyModel {
    enum Action {
        case reveal, save, saved
    }

    static let fileName = "Rokan Recovery Key.txt"

    let password = SecretBuffer()
    private(set) var rootOutcome: RootChangeOutcome?
    private(set) var key: RecoveryKey?
    private(set) var qr: CGImage?
    private(set) var pending: Action?
    private(set) var failure: (action: Action, message: String)?
    private(set) var files = 0
    @ObservationIgnored private var presentation = 0
    @ObservationIgnored private var generation: UInt64 = 0
    private var changeRoot: KeysStore?
    @ObservationIgnored private let app: AppModel
    @ObservationIgnored private let saver: any FileSaver

    init(app: AppModel, saver: any FileSaver) {
        self.app = app
        self.saver = saver
    }

    var needsPassword: Bool { app.lock.password }
    var words: [String] { key?.words.split(separator: " ").map(String.init) ?? [] }

    static func columns(_ count: Int) -> [[Int]] {
        let height = max((count + 3) / 4, 1)
        return stride(from: 1, through: count, by: height).map { Array($0...min($0 + height - 1, count)) }
    }

    func error(_ action: Action) -> String? {
        failure?.action == action ? failure?.message : nil
    }

    private func watchLock() {
        let ticket = presentation
        generation = app.lockGeneration
        withObservationTracking { _ = app.lockGeneration } onChange: { [weak self] in
            Task { @MainActor in
                guard let self, self.presentation == ticket else { return }
                if self.confirmingRoot { self.clearSecrets() } else { self.close() }
            }
        }
    }

    var changingRoot: Bool { changeRoot != nil }
    var confirmingRoot: Bool { changingRoot && pending == .saved }

    func open(changeRoot: KeysStore? = nil) {
        guard !confirmingRoot else { return }
        close()
        self.changeRoot = changeRoot
        watchLock()
        if !needsPassword {
            let ticket = presentation
            Task { if valid(ticket) { await reveal() } }
        }
    }

    private func clearSecrets() {
        key = nil
        qr = nil
        password.clear()
    }

    func close() {
        guard !confirmingRoot else { return }
        presentation += 1
        changeRoot?.changeRootCancel()
        changeRoot = nil
        rootOutcome = nil
        clearSecrets()
        pending = nil
        failure = nil
    }

    private func display(_ key: RecoveryKey) {
        self.key = key
        qr = QRCode.image(for: key.words)
    }

    func reveal() async {
        guard key == nil, pending == nil else { return }
        let password = password.take()
        if needsPassword, password == nil { return }
        let ticket = begin(.reveal)
        do {
            let key = if let changeRoot {
                try await changeRoot.changeRootStart(password: password).get()
            } else {
                try await app.recoveryWords(password: password)
            }
            if valid(ticket), !app.lockedNow { display(key) }
        } catch {
            fail(ticket, .reveal, error)
        }
        end(ticket)
    }

    func save() async {
        guard let key, pending == nil else { return }
        let ticket = begin(.save)
        do {
            if try await saver.save(suggestedName: Self.fileName, text: key.words + "\n"), valid(ticket) { files += 1 }
        } catch {
            fail(ticket, .save, error)
        }
        end(ticket)
    }

    func confirmRoot() {
        guard let changeRoot, key != nil, pending == nil else { return }
        let ticket = begin(.saved)
        Task {
            defer { end(ticket) }
            do {
                rootOutcome = try await changeRoot.changeRootConfirm().get()
                self.changeRoot = nil
                clearSecrets()
            } catch {
                fail(ticket, .saved, error)
            }
        }
    }

    func markSaved() async -> Bool {
        guard !changingRoot, pending == nil else { return false }
        let id: String
        if case .markFailed(let rootId) = rootOutcome {
            id = rootId
        } else if let key {
            id = key.rootId
        } else {
            return false
        }
        let ticket = begin(.saved)
        defer { end(ticket) }
        do {
            try await app.settings.setRecoverySaved(id)
            guard valid(ticket) else { return false }
            if rootOutcome != nil { rootOutcome = .complete }
            return true
        } catch {
            fail(ticket, .saved, error)
            return false
        }
    }

    private func begin(_ action: Action) -> Int {
        pending = action
        failure = nil
        return presentation
    }

    private func valid(_ ticket: Int) -> Bool {
        ticket == presentation && generation == app.lockGeneration
    }

    private func fail(_ ticket: Int, _ action: Action, _ error: any Error) {
        if valid(ticket) { failure = (action, error.message) }
    }

    private func end(_ ticket: Int) {
        if ticket == presentation { pending = nil }
    }
}

struct RecoveryKeySheet: View {
    let recovery: RecoveryKeyModel
    let close: () -> Void
    let markSaved: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            Text(L(recovery.changingRoot ? "ui-root-change-title" : SecurityModel.Sheet.recovery.titleID))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .accessibilityAddTraits(.isHeader)
            if recovery.key != nil {
                words
            } else if recovery.needsPassword {
                BackupText.paragraph("ui-recovery-password", theme: theme)
                TextInput(
                    "ui-lock-password", text: Bindable(recovery.password).value, identifier: "security-recovery-password", secure: true,
                    error: recovery.error(.reveal), focusOnAppear: true
                )
            }
            if !recovery.needsPassword, let error = recovery.error(.reveal) {
                ErrorText(text: error)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("security-recovery-error")
            }
            HStack(spacing: theme.spacing(2)) {
                if recovery.key != nil {
                    ActionButton(
                        "ui-recovery-save", icon: nil, identifier: "security-recovery-save", busy: recovery.pending == .save,
                        error: recovery.error(.save), succeeded: recovery.files
                    ) {
                        Task { await recovery.save() }
                    }
                    .disabled(recovery.confirmingRoot)
                }
                Spacer()
                Button(L("ui-recovery-close")) { close() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(recovery.confirmingRoot)
                    .accessibilityIdentifier("security-recovery-close")
                if recovery.key != nil {
                    ActionButton(
                        recovery.changingRoot ? "ui-root-change-confirm" : SecurityModel.Sheet.recovery.confirmID,
                        icon: nil, identifier: "security-recovery-saved",
                        busy: recovery.pending == .saved, error: recovery.error(.saved), action: markSaved
                    )
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                } else if recovery.needsPassword {
                    ActionButton(
                        "ui-recovery-reveal", icon: nil, identifier: "security-recovery-reveal", busy: recovery.pending == .reveal, error: nil
                    ) {
                        Task { await recovery.reveal() }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                } else if recovery.pending == .reveal {
                    Spinner()
                }
            }
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(theme.metrics.sheetWidth))
        .floating()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-security-recovery")
        .dropdownHost()
    }

    private var words: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(4)) {
            if recovery.changingRoot {
                BackupText.paragraph(recovery.confirmingRoot ? "ui-root-change-progress" : "ui-root-change-note", theme: theme)
            }
            BackupText.paragraph("ui-recovery-intro", theme: theme)
            HStack(alignment: .top, spacing: theme.spacing(4)) {
                HStack(alignment: .top, spacing: theme.spacing(4)) {
                    let words = recovery.words
                    ForEach(RecoveryKeyModel.columns(words.count), id: \.self) { column in
                        VStack(alignment: .leading, spacing: theme.spacing(1)) {
                            ForEach(column, id: \.self) { number in
                                HStack(spacing: theme.spacing(1)) {
                                    Text(number.formatted(.number.locale(Labels.shared.locale)))
                                        .font(Font(theme.font(.small))).numeric()
                                        .foregroundStyle(theme.color(.textTertiary))
                                        .frame(minWidth: CGFloat(theme.metrics.icon), alignment: .trailing)
                                    Text(words[number - 1])
                                        .font(Font(theme.font(.mono)))
                                        .foregroundStyle(theme.color(.textEmphasis))
                                }
                                .accessibilityElement(children: .ignore)
                                .accessibilityLabel(labelCount(id: "ui-recovery-word-n", n: UInt32(number)))
                                .accessibilityValue(words[number - 1])
                                .accessibilityAddTraits(.isStaticText)
                                .accessibilityIdentifier("security-recovery-word-\(number)")
                            }
                        }
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if let image = recovery.qr {
                    let side = QRCode.side(image, fitting: CGFloat(theme.metrics.h28) * 6)
                    Image(image, scale: 1, label: Text(L("ui-recovery-qr")))
                        .interpolation(.none)
                        .resizable()
                        .frame(width: side, height: side)
                        .padding(theme.spacing(2))
                        .background(Color.white)
                        .accessibilityIdentifier("security-recovery-qr")
                }
            }
            Text(L("ui-recovery-not-wallet"))
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}
