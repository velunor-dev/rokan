// Security settings and shared password sheets. Unknown password state cannot be treated as unset. Withhold
// password actions and recovery display until Rust can say whether authentication is required. Setting a password
// cannot protect earlier keychain backups retroactively.
//
// Only explicit submission takes the password buffers. Consume them before validation so failures leave no draft.
// Ignore completion after the originating presentation ends.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class SecurityModel {
    enum Sheet: String, Identifiable {
        case set, change, remove, recovery, export

        var id: String { rawValue }

        var openID: String {
            switch self {
            case .set: "ui-security-password-set"
            case .change: "ui-security-password-change"
            case .remove: "ui-security-password-remove"
            case .recovery: "ui-security-recovery-show"
            case .export: "ui-backup-export-open"
            }
        }

        var titleID: String {
            switch self {
            case .set: "ui-security-set-title"
            case .change: "ui-security-change-title"
            case .remove: "ui-security-remove-title"
            case .recovery: "ui-recovery-title"
            case .export: "ui-backup-export-title"
            }
        }

        var confirmID: String {
            switch self {
            case .set: "ui-security-set-confirm"
            case .change: "ui-security-change-confirm"
            case .remove: "ui-security-remove-confirm"
            case .recovery: "ui-recovery-saved"
            case .export: "ui-backup-export-confirm"
            }
        }
    }

    let current = SecretBuffer()
    let newPassword = SecretBuffer()
    let repeated = SecretBuffer()
    let recovery: RecoveryKeyModel
    let export: ExportModel
    private(set) var sheet: Sheet?
    private(set) var pending = false
    enum PasswordField { case current, new, repeated }

    private(set) var problem: String?
    private(set) var invalid: PasswordField?
    @ObservationIgnored private var presentations = 0
    @ObservationIgnored private let app: AppModel

    init(app: AppModel, saver: any FileSaver) {
        self.app = app
        recovery = RecoveryKeyModel(app: app, saver: saver)
        export = ExportModel(app: app)
    }

    static func buttons(_ lock: LockView) -> [Sheet] {
        if lock.passwordUnknown { return [] }
        return lock.password ? [.change, .remove] : [.set]
    }

    static func note(_ lock: LockView) -> String? {
        lock.passwordUnknown ? lock.passwordNote : nil
    }

    static func canShowRecovery(_ lock: LockView) -> Bool {
        !lock.passwordUnknown
    }

    static func passwordStatus(_ lock: LockView) -> String? {
        lock.passwordUnknown ? nil : lock.password ? "ui-security-password-on" : "ui-security-password-off"
    }

    static func recoveryStatus(_ saved: Bool) -> String {
        saved ? "ui-security-recovery-saved" : "ui-security-recovery-unsaved"
    }

    func open(_ sheet: Sheet) {
        discard()
        self.sheet = sheet
        if sheet == .recovery { recovery.open() }
        if sheet == .export { export.open() }
    }

    func cancel() {
        discard()
        sheet = nil
    }

    func clearPasswords() {
        [current, newPassword, repeated].forEach { $0.clear() }
    }

    private func discard() {
        presentations += 1
        clearPasswords()
        problem = nil
        invalid = nil
        pending = false
        recovery.close()
        export.close()
    }

    func submit() async {
        guard let sheet, !pending else { return }
        let (current, new, again) = (current.take(), newPassword.take(), repeated.take())
        let request: () async throws -> Void
        switch sheet {
        case .remove:
            guard let current else { return refuse(.current) }
            request = { [app] in try await app.removePassword(current: current) }
        case .set, .change:
            guard sheet == .set || current != nil else { return refuse(.current) }
            if let issue = passwordProblem(required: true, empty: new == nil, matches: new == again) {
                return refuse(issue == .empty ? .new : .repeated)
            }
            guard let new else { return }
            request = { [app] in try await app.setPassword(current: current, newPassword: new) }
        case .recovery, .export:
            return
        }
        problem = nil
        invalid = nil
        pending = true
        let presentation = presentations
        var failure: String?
        do {
            try await request()
        } catch {
            failure = error.message
        }
        guard presentation == presentations else { return }
        pending = false
        if let failure { problem = failure } else { self.sheet = nil }
    }

    private func refuse(_ field: PasswordField) {
        invalid = field
        problem = L(field == .repeated ? "ui-lock-password-mismatch" : "ui-security-password-empty")
    }

    func markSaved() async {
        if await recovery.markSaved() { cancel() }
    }
}

@MainActor struct LockMoments {
    static let minutes = idleMinutes()

    let settings: SettingsStore
    let lock: LockView
    let idle: PickStatus
    let sleep: PickStatus

    var enabled: Bool { lock.password }
    var hintID: String? { enabled ? nil : "ui-security-set-password-first" }

    var choices: [Choice<String>] {
        Self.minutes.map { minutes in
            Choice(
                value: String(minutes),
                title: minutes == 0 ? L("ui-security-idle-never") : labelCount(id: "ui-security-idle-minutes-n", n: minutes),
                identifier: "settings-lock-idle-\(minutes)"
            )
        }
    }

    var selected: String { String(settings.snapshot.lockIdleMinutes) }

    @discardableResult func pick(_ value: String) -> Task<Void, Never> {
        idle.run { [settings] in try await settings.setLockIdleMinutes(UInt32(value) ?? 0) }
    }

    @discardableResult func setSleep(_ on: Bool) -> Task<Void, Never> {
        sleep.run(pending: on) { [settings] in try await settings.setLockOnSleep(on) }
    }
}

struct SecuritySection: View {
    let rows: SettingsRows
    @Environment(AppModel.self) private var app
    @Environment(\.fileSaver) private var saver

    var body: some View {
        SecurityContent(rows: rows, model: SecurityModel(app: app, saver: saver))
    }
}

private struct SecurityContent: View {
    let rows: SettingsRows
    @State private var model: SecurityModel
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings

    init(rows: SettingsRows, model: SecurityModel) {
        self.rows = rows
        _model = State(initialValue: model)
    }

    var body: some View {
        let theme = settings.theme
        let lock = app.lock
        let moments = LockMoments(settings: settings, lock: lock, idle: rows.status("lock-idle"), sleep: rows.status("lock-sleep"))
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            security(lock: lock, moments: moments)
        }
        .onChange(of: app.lockGeneration) { model.cancel() }
        .sheet(item: Binding(get: { model.sheet }, set: { if $0 == nil { model.cancel() } })) { SecuritySheet(model: model, sheet: $0) }
    }

    @ViewBuilder private func security(lock: LockView, moments: LockMoments) -> some View {
        let theme = settings.theme
        SettingsGroup(titleID: "ui-security-credentials") {
            SettingRow(titleID: "ui-security-password", hintID: SecurityModel.passwordStatus(lock), error: SecurityModel.note(lock)) {
                HStack(spacing: theme.spacing(2)) {
                    ForEach(SecurityModel.buttons(lock)) { sheet in
                        Button(L(sheet.openID)) { model.open(sheet) }
                            .accessibilityIdentifier("security-password-\(sheet.rawValue)")
                    }
                }
            }
            SettingRow(
                titleID: "ui-security-recovery", hintID: SecurityModel.recoveryStatus(settings.snapshot.recoverySaved),
                warning: !settings.snapshot.recoverySaved, error: nil
            ) {
                Button(L(SecurityModel.Sheet.recovery.openID)) { model.open(.recovery) }
                    .disabled(!SecurityModel.canShowRecovery(lock))
                    .accessibilityIdentifier("security-recovery-show")
            }.rokanTooltip(L("ui-tip-recovery"))
        }
        SettingsGroup(titleID: "ui-security-auto-lock") {
            SettingRow(titleID: "ui-security-idle", hintID: moments.hintID, error: moments.idle.error) {
                Dropdown(titleID: "ui-security-idle", identifier: "settings-lock-idle", choices: moments.choices, selected: moments.selected) {
                    moments.pick($0)
                }
                .disabled(!moments.enabled)
            }
            SettingRow(titleID: "ui-security-sleep", error: moments.sleep.error) {
                Toggle(L("ui-security-sleep"), isOn: Binding(get: { moments.sleep.value(settings.snapshot.lockOnSleep) }, set: { moments.setSleep($0) }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .disabled(!moments.enabled)
                    .accessibilityIdentifier("settings-lock-sleep")
            }
            SettingRow(titleID: "ui-security-lock-now", error: nil) {
                HStack(spacing: theme.spacing(2)) {
                    if let shortcut = settings.shortcut(.lock) {
                        Text(ShortcutsSection.keyLabel(shortcut))
                            .font(.system(size: CGFloat(theme.metrics.caption), design: .monospaced))
                            .foregroundStyle(theme.color(.textTertiary))
                    }
                    Button {
                        Task { await app.lockApp() }
                    } label: {
                        Label(L("ui-security-lock"), icon: .lock)
                    }
                    .disabled(!moments.enabled)
                    .accessibilityIdentifier("security-lock-now")
                }
            }
        }
        SettingsGroup(titleID: "ui-security-while-locked") {
            SettingRow(titleID: "ui-security-locked-work", hintID: "ui-security-locked-work-hint", error: nil) {
                state("ui-security-locked-work-state")
            }
            SettingRow(titleID: "ui-security-locked-notices", error: nil) {
                state("ui-security-locked-notices-state")
            }
        }
    }

    private func state(_ id: String) -> some View {
        Text(L(id))
            .font(Font(settings.theme.font(.body)))
            .foregroundStyle(settings.theme.color(.textSecondary))
    }
}

struct SecuritySheet: View {
    let model: SecurityModel
    let sheet: SecurityModel.Sheet

    var body: some View {
        switch sheet {
        case .recovery:
            RecoveryKeySheet(recovery: model.recovery, close: model.cancel) {
                Task { await model.markSaved() }
            }
            .onDisappear { model.recovery.close() }
        case .export: ExportSheet(model: model)
        case .set, .change, .remove: PasswordSheet(model: model, sheet: sheet)
        }
    }
}

private struct PasswordSheet: View {
    let model: SecurityModel
    let sheet: SecurityModel.Sheet
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            Text(L(sheet.titleID))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .accessibilityAddTraits(.isHeader)
            if sheet == .set {
                Label(L("ui-security-set-warning"), icon: .warning)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.statusWarn))
                    .fixedSize(horizontal: false, vertical: true)
                Button(L("ui-security-show-recovery-first")) { model.open(.recovery) }
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .font(Font(theme.font(.body)))
                    .accessibilityIdentifier("security-show-recovery")
            } else {
                TextInput(
                    "ui-security-current-password", text: Bindable(model.current).value, identifier: "security-current-password",
                    secure: true, error: model.invalid == .current ? model.problem : nil, focusOnAppear: true
                )
            }
            if sheet != .remove {
                TextInput(
                    "ui-lock-new-password", text: Bindable(model.newPassword).value, identifier: "security-new-password", secure: true,
                    error: model.invalid == .new ? model.problem : nil, placeholder: L("ui-lock-new-password"), focusOnAppear: sheet == .set
                )
                TextInput("ui-lock-repeat-password", text: Bindable(model.repeated).value, identifier: "security-repeat-password", secure: true,
                          error: model.invalid == .repeated ? model.problem : nil, placeholder: L("ui-lock-repeat-password"))
            }
            if let problem = model.problem, model.invalid == nil {
                ErrorText(text: problem)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("security-problem")
            }
            HStack(spacing: theme.spacing(sheet == .remove ? 5 : 2)) {
                Spacer()
                Button(L("ui-cancel")) { model.cancel() }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .focusRing(sheet == .remove, theme: theme, radius: CGFloat(theme.metrics.radius))
                    .keyboardShortcut(sheet == .remove ? .defaultAction : nil)
                    .accessibilityIdentifier("security-sheet-cancel")
                    .disabled(model.pending)
                ActionButton(sheet.confirmID, icon: nil, identifier: "security-sheet-confirm", busy: model.pending, error: nil) {
                    Task { await model.submit() }
                }
                .keyboardShortcut(sheet == .remove ? nil : .defaultAction)
                .buttonStyle(RokanButtonStyle(kind: sheet == .remove ? .danger : .primary))
            }
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
        .floating()
        .accessibilityElement(children: .contain)
        .cancelsOnEscape(model.pending ? nil : { @MainActor in model.cancel() })
        .accessibilityIdentifier("sheet-security-\(sheet.rawValue)")
        .dropdownHost()
        .onDisappear { model.clearPasswords() }
    }
}
