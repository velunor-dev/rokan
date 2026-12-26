// Inline file naming. Only an explicit naming request should take focus, including when the bar has yet
// to mount. Lock the draft while committing through FilesPanelModel.
import AppKit
import RokanKit
import SwiftUI

struct FileNameBar: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(FilesStore.self) private var files

    var body: some View {
        let theme = settings.theme
        let model = window.files
        let files = files
        HStack(spacing: theme.spacing(2)) {
            CommandField(
                text: model.nameDraft, placeholder: L("ui-files-name"), identifier: "files-name", request: model.nameFocus,
                focusOnAppear: model.nameFocusOnAppear, locked: model.nameBusy
            ) {
                model.nameDraft = $0
            } command: { selector in
                switch selector {
                case #selector(NSResponder.insertNewline(_:)):
                    if let commit = model.commitName(store: files) { Task { await commit() } }
                case #selector(NSResponder.cancelOperation(_:)): model.cancelName()
                default: return false
                }
                return true
            }
            if let error = model.nameError {
                ErrorText(text: error)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .rokanTooltip(error, when: .truncated)
                    .accessibilityIdentifier("files-name-error")
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .padding(.bottom, theme.spacing(1))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("files-name-bar")
        .onAppear { model.nameAppeared() }
        .onChange(of: model.nameFocus) { model.nameAppeared() }
    }
}
