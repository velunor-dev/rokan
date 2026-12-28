// General settings. Save the selected editor's path unchanged. An empty path requests the default text editor
// in Services, while cancelling the picker must leave the existing choice intact.
// Keep export feedback in the window's row status and discard a panel selection after lock.
import RokanCore
import RokanKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor struct EditorSetting {
    let settings: SettingsStore
    let picker: any FilePicker
    let status: PickStatus

    var chosen: Bool { !settings.snapshot.editorApp.isEmpty }

    var name: String {
        guard chosen else { return L("ui-settings-editor-default") }
        let app = URL(filePath: settings.snapshot.editorApp)
        return (app.pathExtension == "app" ? app.deletingPathExtension() : app).lastPathComponent
    }

    func choose() async {
        guard let path = await picker.pick(directory: false, types: [.application]) else { return }
        await save(path)
    }

    func reset() async {
        await save("")
    }

    private func save(_ path: String) async {
        let pick = status.start()
        status.finish(pick, error: await settings.setEditorApp(path).message)
    }
}

@MainActor struct LaunchSetting {
    let settings: SettingsStore
    let status: PickStatus

    var choices: [Choice<String>] {
        [
            Choice(value: "none", title: L("ui-settings-launch-none"), identifier: "settings-launch-none"),
            Choice(value: "restore", title: L("ui-settings-launch-restore"), identifier: "settings-launch-restore"),
        ]
    }

    var selected: String { settings.snapshot.restoreConnections ? "restore" : "none" }

    @discardableResult func pick(_ value: String) -> Task<Void, Never> {
        status.run { [settings] in try await settings.setRestoreConnections(value == "restore") }
    }
}

@MainActor struct LogSetting {
    let app: AppModel
    let paths: any PathSaver
    let status: PickStatus

    @discardableResult func export() -> Task<Void, Never> {
        let generation = app.lockGeneration
        return status.run {
            let name = exportName(file: .diagnostic)
            guard let choice = await paths.chooseLog(suggestedName: name),
                  generation == app.lockGeneration, !app.lockedNow else { return }
            try await app.exportLog(path: choice.path, redact: choice.redact)
        }
    }
}

@MainActor struct OpenerSetting {
    let settings: SettingsStore
    let status: PickStatus

    var choices: [Choice<String>] {
        [
            Choice(value: "built-in", title: L("ui-settings-file-opener-built-in"), identifier: "settings-file-opener-built-in"),
            Choice(value: "external", title: L("ui-settings-file-opener-external"), identifier: "settings-file-opener-external"),
        ]
    }

    var selected: String { settings.snapshot.fileOpener == .builtIn ? "built-in" : "external" }

    @discardableResult func pick(_ value: String) -> Task<Void, Never> {
        status.run { [settings] in try await settings.setFileOpener(value == "external" ? .external : .builtIn) }
    }
}

struct GeneralSection: View {
    let rows: SettingsRows
    @Environment(AppModel.self) private var app
    @Environment(\.pathSaver) private var paths
    @Environment(\.revealer) private var revealer
    @Environment(SettingsStore.self) private var settings
    @Environment(\.filePicker) private var picker

    var body: some View {
        let editor = EditorSetting(settings: settings, picker: picker, status: rows.status("editor-app"))
        let opener = OpenerSetting(settings: settings, status: rows.status("file-opener"))
        let autoConnect = rows.status("auto-connect")
        let launch = LaunchSetting(settings: settings, status: rows.status("launch"))
        let theme = settings.theme
        let noticeStatus = rows.status("transfer-notice")
        let log = LogSetting(app: app, paths: paths, status: rows.status("log-export"))
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            SettingsGroup(titleID: "ui-settings-general") {
                SettingRow(titleID: "ui-language", error: nil) {
                    LanguagePicker(status: rows.status("language"))
                }
                SettingRow(titleID: "ui-settings-file-opener", error: opener.status.error) {
                    Dropdown(
                        titleID: "ui-settings-file-opener", identifier: "settings-file-opener", choices: opener.choices,
                        selected: opener.selected
                    ) { opener.pick($0) }
                }
                SettingRow(titleID: "ui-settings-editor", hintID: "ui-settings-editor-hint", error: editor.status.error) {
                    HStack(spacing: theme.spacing(2)) {
                        Text(editor.name)
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.text))
                            .accessibilityIdentifier("settings-editor-name")
                        ActionButton("ui-settings-editor-choose", icon: nil, identifier: "settings-editor-choose", busy: false, error: nil) {
                            Task { await editor.choose() }
                        }
                        if editor.chosen {
                            ActionButton("ui-settings-editor-reset", icon: nil, identifier: "settings-editor-reset", busy: false, error: nil) {
                                Task { await editor.reset() }
                            }
                        }
                    }
                }
                SettingRow(titleID: "ui-settings-auto-connect", hintID: "ui-settings-auto-connect-hint", error: autoConnect.error) {
                    Toggle(L("ui-settings-auto-connect"), isOn: Binding(get: { autoConnect.value(settings.snapshot.autoConnect) }, set: { on in
                        autoConnect.run(pending: on) { try await settings.setAutoConnect(on) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("settings-auto-connect")
                }
                SettingRow(titleID: "ui-settings-launch", error: launch.status.error) {
                    Dropdown(
                        titleID: "ui-settings-launch", identifier: "settings-launch", choices: launch.choices,
                        selected: launch.selected
                    ) { launch.pick($0) }
                }
            }
            SettingsGroup(titleID: "ui-notifications") {
                SettingRow(titleID: "ui-transfer-notice", error: noticeStatus.error) {
                    Toggle(L("ui-transfer-notice"), isOn: Binding(get: { noticeStatus.value(settings.snapshot.transferNotice) }, set: { on in
                        noticeStatus.run(pending: on) { try await settings.setTransferNotice(on) }
                    }))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("transfer-notice")
                }
            }
            SettingsGroup(titleID: "ui-diagnostics") {
                SettingRow(titleID: "ui-log-verbose", hintID: "ui-log-verbose-hint", error: nil) {
                    Toggle(L("ui-log-verbose"), isOn: Bindable(app).verboseLogging)
                        .toggleStyle(RokanToggle())
                        .labelsHidden()
                        .accessibilityIdentifier("log-verbose")
                }
                SettingRow(titleID: "ui-log-title", hintID: "ui-log-hint", error: nil) {
                    HStack(spacing: theme.spacing(2)) {
                        ActionButton("ui-log-export", icon: nil, identifier: "log-export", busy: log.status.isWriting, error: nil) {
                            log.export()
                        }
                        Button(L("ui-transfers-action-reveal")) {
                            if let path = app.logDirectory { revealer.reveal(path) }
                        }
                        .buttonStyle(RokanButtonStyle(kind: .text))
                        .accessibilityIdentifier("log-reveal")
                    }
                }
            }
            .disabled(app.logDirectory == nil)
            .sheet(isPresented: Binding(get: { log.status.error != nil }, set: { if !$0 { _ = log.status.start() } })) {
                let close = { _ = log.status.start() }
                ConfirmDialog(title: L("ui-log-export-failed"), description: log.status.error ?? "",
                              action: L("ui-close"), danger: false, identifier: "log-error", cancelTitle: nil,
                              cancel: close, confirm: close)
            }
        }
    }
}
