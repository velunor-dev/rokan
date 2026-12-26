// Backup export and restore views. Take the password only after destination selection and check both the
// presentation ticket and lock generation before exporting and applying the result. Rust writes the backup.
//
// Restore confirmation is destructive, so Return cancels. Keep the archive and password
// warnings tied to Rust's plan. Staging can still leave a pending restore after an error. See RestoreFlow.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class ExportModel {
    let password = SecretBuffer()
    private(set) var pending = false
    private(set) var problem: String?
    private(set) var exported: String?
    @ObservationIgnored private var presentation = 0
    @ObservationIgnored private var generation: UInt64 = 0
    @ObservationIgnored private let app: AppModel

    init(app: AppModel) {
        self.app = app
    }

    var needsPassword: Bool { app.lock.password }

    var allowed: Bool { exportAllowed(required: needsPassword, empty: password.value.isEmpty) }

    func open() {
        close()
        generation = app.lockGeneration
    }

    func close() {
        presentation += 1
        password.clear()
        pending = false
        problem = nil
        exported = nil
    }

    func export(to paths: any PathSaver) async {
        guard !pending, exported == nil else { return }
        if !allowed {
            problem = L("ui-security-password-empty")
            return
        }
        let ticket = presentation
        pending = true
        problem = nil
        if let path = await paths.choose(suggestedName: exportName(file: .backup), ext: RestoreFlow.fileExtension), valid(ticket) {
            let password = password.take()
            do {
                try await app.exportBackup(path: path, password: password)
                if valid(ticket) { exported = path }
            } catch {
                if valid(ticket) { problem = error.message }
            }
        }
        if ticket == presentation { pending = false }
    }

    private func valid(_ ticket: Int) -> Bool {
        ticket == presentation && generation == app.lockGeneration
    }
}

struct ExportSheet: View {
    let model: SecurityModel
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pathSaver) private var paths

    var body: some View {
        let theme = settings.theme
        let export = model.export
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title(SecurityModel.Sheet.export.titleID, theme: theme)
            BackupText.paragraph("ui-backup-export-hint", theme: theme)
            BackupText.paragraph("ui-backup-export-note", theme: theme)
            if let exported = export.exported {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    BackupText.paragraph("ui-backup-exported", theme: theme)
                    Text(exported)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("backup-export-done")
            } else if export.needsPassword {
                BackupText.paragraph("ui-backup-export-password", theme: theme)
                TextInput(
                    "ui-lock-password", text: Bindable(export.password).value, identifier: "backup-export-password", secure: true,
                    focusOnAppear: true
                )
            }
            BackupText.problem(export.problem, identifier: "backup-export-problem")
            HStack(spacing: theme.spacing(2)) {
                Spacer()
                if export.exported != nil {
                    Button(L("ui-done")) { model.cancel() }
                        .buttonStyle(RokanButtonStyle(kind: .primary))
                        .keyboardShortcut(.defaultAction)
                        .accessibilityIdentifier("backup-export-close")
                } else {
                    Button(L("ui-cancel")) { model.cancel() }
                        .keyboardShortcut(.cancelAction)
                        .accessibilityIdentifier("backup-export-cancel")
                    ActionButton(
                        SecurityModel.Sheet.export.confirmID, icon: nil, identifier: "backup-export-confirm", busy: export.pending, error: nil
                    ) {
                        Task { await export.export(to: paths) }
                    }
                    .disabled(!export.allowed)
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
        .floating()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-security-export")
        .onDisappear { export.close() }
    }
}

struct RestoreBackupButton: View {
    let identifier: String
    @Environment(AppModel.self) private var model
    @Environment(\.filePicker) private var picker

    var body: some View {
        Button(L("ui-backup-restore-open")) {
            model.restore.start(picker: picker)
        }
        .accessibilityIdentifier(identifier)
    }
}

struct RestoreNotice: View {
    let plan: RestorePlan
    @Environment(AppModel.self) private var model

    var body: some View {
        if model.cloud.snapshot.accountActive {
            Text(L("ui-cloud-restart-account")).accessibilityIdentifier("restore-sign-out")
        }
        if plan.undoWords {
            Text(L("ui-cloud-undo-words")).accessibilityIdentifier("restore-undo-words")
        }
    }
}

struct RestoreSheet: View {
    let flow: RestoreFlow
    @State private var reviewed = false

    var passwordSource: (hint: String, title: String, value: String) {
        if let backup = flow.snapshot.cloudBackup {
            return ("ui-cloud-restore-password", L("ui-cloud-backup"), backup.source)
        }
        return ("ui-backup-restore-password", L("ui-files-kind-file"), flow.snapshot.fileName)
    }
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings

    private var confirming: Bool {
        if case .confirm = flow.snapshot.step { return true }
        return false
    }

    private func bullet(_ id: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: settings.theme.spacing(1)) {
            Text("•")
            BackupText.paragraph(id, theme: settings.theme)
        }
    }

    var body: some View {
        if let preview = flow.snapshot.preview, case .confirm(let created, let sameRoot, let replacesData) = flow.snapshot.step, !reviewed {
            RestorePreviewSheet(flow: flow, preview: preview, created: created, sameRoot: sameRoot, replacesData: replacesData) { reviewed = true }
        } else {
            content
        }
    }

    private var confirmID: String {
        if flow.snapshot.undoAt != nil { return "ui-cloud-undo-confirm" }
        return flow.snapshot.preview == nil ? "ui-backup-restore-confirm" : "ui-cloud-restart-confirm"
    }

    private var content: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(4)) {
            let title = flow.snapshot.undoAt == nil ? "ui-backup-restore-question" : "ui-cloud-undo-title"
            BackupText.title(confirming ? title : "ui-backup-restore-title", theme: theme)
            switch flow.snapshot.step {
            case .checking:
                HStack(spacing: theme.spacing(2)) {
                    Spinner()
                    BackupText.paragraph("ui-backup-checking", theme: theme)
                }
                .accessibilityElement(children: .combine)
                .accessibilityIdentifier("restore-checking")
            case .password:
                let source = passwordSource
                BackupText.paragraph(source.hint, theme: theme)
                KeyValueLine(title: source.title, value: source.value, identifier: "restore-file")
                TextInput("ui-lock-password", text: Bindable(flow.password).value, identifier: "restore-password", secure: true, error: flow.snapshot.problem, focusOnAppear: true)
            case .words:
                BackupText.paragraph("ui-backup-restore-words", theme: theme)
                RecoveryWordsField(words: flow.words, identifier: "restore-words", flow: flow, error: flow.snapshot.problem)
            case .confirm(let created, let sameRoot, let replacesData):
                if let at = flow.snapshot.undoAt {
                    Text(L("ui-cloud-undo-note", ["time": AccountSection.time(at)]))
                } else {
                    Text(L("ui-backup-created", ["time": created]))
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.text))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("restore-created")
                }
                let plan = restorePlan(sameRoot: sameRoot, replacesData: replacesData, rootMissing: flow.snapshot.rootMissing, password: model.lock.password)
                RestoreNotice(plan: plan)
                ForEach(plan.notes, id: \.self) { bullet($0) }
            case .failed, nil:
                EmptyView()
            }
            switch flow.snapshot.step {
            case .password, .words: EmptyView()
            default: BackupText.problem(flow.snapshot.problem, action: flow.snapshot.problemAction, identifier: "restore-problem")
            }
            HStack(spacing: theme.spacing(confirming ? 5 : 2)) {
                Spacer()
                Button(L("ui-cancel")) { flow.close() }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .focusRing(confirming, theme: theme, radius: CGFloat(theme.metrics.radius))
                    .keyboardShortcut(confirming ? .defaultAction : nil)
                    .disabled(flow.snapshot.restoring)
                    .accessibilityIdentifier("restore-cancel")
                switch flow.snapshot.step {
                case .password, .words:
                    ActionButton("ui-continue", icon: nil, identifier: "restore-continue", busy: flow.snapshot.busy, error: nil) {
                        flow.submit()
                    }
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                case .confirm:
                    ActionButton(
                        confirmID, icon: nil, identifier: "restore-confirm", role: flow.snapshot.undoAt == nil ? .destructive : nil, busy: flow.snapshot.busy, error: nil
                    ) {
                        flow.confirm()
                    }
                    .buttonStyle(RokanButtonStyle(kind: flow.snapshot.undoAt == nil ? .danger : .primary))
                case .checking, .failed, nil:
                    EmptyView()
                }
            }
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(theme.metrics.sheetWidth))
        .floating()
        .accessibilityElement(children: .contain)
        .cancelsOnEscape(flow.snapshot.restoring ? nil : { @MainActor in flow.close() })
        .accessibilityIdentifier("sheet-restore")
    }
}

struct RestorePendingPage: View {
    let model: AppModel
    let quit: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let flow = model.restore
        VStack(spacing: theme.spacing(4)) {
            VStack(spacing: theme.spacing(3)) {
                Image(nsImage: NSImage(named: NSImage.applicationIconName) ?? NSImage())
                    .resizable()
                    .frame(width: CGFloat(theme.metrics.h28) * 2, height: CGFloat(theme.metrics.h28) * 2)
                    .accessibilityHidden(true)
                BackupText.title("ui-backup-pending-title", theme: theme)
                    .accessibilityIdentifier("restore-pending-title")
            }
            BackupText.paragraph("ui-backup-pending-note", theme: theme)
            BackupText.problem(flow.snapshot.problem, action: flow.snapshot.problemAction, identifier: "restore-pending-problem")
            HStack(spacing: theme.spacing(2)) {
                ActionButton("ui-backup-pending-cancel", icon: nil, identifier: "restore-cancel-pending", busy: flow.snapshot.busy, error: nil) {
                    flow.cancelPending()
                }
                Button(L("ui-backup-pending-quit")) { quit() }
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                    .accessibilityIdentifier("restore-quit")
            }
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: CGFloat(theme.metrics.minWindowWidth) / 2)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

@MainActor enum BackupText {
    static func title(_ id: String, theme: Theme) -> some View {
        Text(L(id))
            .font(Font(theme.font(.dialogTitle)))
            .foregroundStyle(theme.color(.textEmphasis))
            .accessibilityAddTraits(.isHeader)
    }

    static func paragraph(_ id: String, theme: Theme) -> some View {
        Text(L(id))
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.text))
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder static func problem(_ text: String?, action: CloudAction? = nil, identifier: String) -> some View {
        if let text {
            ErrorText(text: text)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier(identifier)
            CloudErrorAction(action: action)
        }
    }
}
