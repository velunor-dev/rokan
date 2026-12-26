import RokanKit
import SwiftUI

struct BackupSection: View {
    @Environment(AppModel.self) private var app
    @Environment(\.fileSaver) private var saver

    var body: some View {
        BackupContent(model: SecurityModel(app: app, saver: saver))
    }
}

private struct BackupContent: View {
    @State private var model: SecurityModel
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window

    init(model: SecurityModel) {
        _model = State(initialValue: model)
    }

    var body: some View {
        SettingsGroup(titleID: "ui-settings-import-backup") {
            SettingRow(titleID: "ui-import-title", error: nil) {
                Button(L("ui-welcome-import-open")) { window.openImporter() }
                    .accessibilityIdentifier("settings-import")
            }
            SettingRow(titleID: "ui-backup-export", hintID: "ui-backup-export-hint", error: nil) {
                Button(L(SecurityModel.Sheet.export.openID)) { model.open(.export) }
                    .accessibilityIdentifier("security-backup-export")
            }
            SettingRow(titleID: "ui-backup-restore", error: nil) {
                RestoreBackupButton(identifier: "security-backup-restore")
            }
        }
        .onChange(of: app.lockGeneration) { model.cancel() }
        .sheet(item: Binding(get: { model.sheet }, set: { if $0 == nil { model.cancel() } })) { SecuritySheet(model: model, sheet: $0) }
    }
}
