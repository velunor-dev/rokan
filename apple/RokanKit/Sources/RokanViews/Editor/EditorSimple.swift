// Simple connection editor. Preserve authentication lists the single-method control cannot represent and
// offer advanced editing instead. Derive the name hint only from a successfully parsed host so rejected input
// cannot leak into the placeholder.
import RokanCore
import RokanKit
import SwiftUI

struct EditorSimple: View {
    let model: EditorModel
    let focus: Bool
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let fields = EditorFields(model: model, theme: theme)
        let snapshot = model.editor.snapshot
        let width = CGFloat(theme.metrics.editorSimpleWidth)
        VStack(alignment: .leading, spacing: theme.spacing(3)) {
            EditorNotices(model: model)
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                fields.input("ui-editor-user", .text(.user), identifier: "editor-user", error: .user, mono: true, focusOnAppear: focus)
                    .frame(width: width * 2 / 9)
                fields.input("ui-editor-host", .text(.host), identifier: "editor-host", error: .host, mono: true, note: "ui-editor-host-note")
                fields.input("ui-editor-port", .text(.port), identifier: "editor-port", error: .port, mono: true)
                    .frame(width: width * 16 / 135)
            }
            fields.labeled("ui-editor-section-auth", identifier: "editor-auth", error: .auth) {
                if let summary = model.authSummary {
                    HStack(spacing: theme.spacing(2)) {
                        Text(summary)
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.text))
                            .accessibilityIdentifier("editor-auth-summary")
                        Button(L("ui-editor-auth-advanced")) { model.openAdvanced(.auth) }
                            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                            .accessibilityIdentifier("editor-auth-advanced")
                    }
                } else {
                    SegControl(labelID: "ui-editor-section-auth", choices: model.authKindChoices, selected: model.authKind) {
                        if let kind = $0 { model.pickAuth(kind) }
                    }
                }
            }
            switch model.authKind {
            case .password?: fields.password(snapshot, note: true)
            case .key?: keys(fields, snapshot)
            case .agent?, nil: EmptyView()
            }
            if snapshot.passwordClearedOnSave { fields.warning("ui-editor-password-cleared", identifier: "editor-password-cleared") }
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                fields.input(
                    "ui-editor-name", .text(.name), identifier: "editor-name", error: .name, placeholder: model.namePlaceholder,
                    note: "ui-editor-name-note"
                )
                fields.labeled("ui-editor-group", identifier: "editor-group", error: .group) {
                    Dropdown(
                        titleID: "ui-editor-group", identifier: "editor-group", choices: model.groupChoices, selected: snapshot.group ?? "",
                        fills: true
                    ) { model.setGroup($0) }
                }
                .frame(width: width * 8 / 27)
            }
        }
        .padding(theme.spacing(4))
    }

    @ViewBuilder private func keys(_ fields: EditorFields, _ snapshot: EditorSnapshot) -> some View {
        let choices = model.keyChoices
        let labelID = "ui-editor-auth-key"
        fields.labeled(labelID, identifier: "editor-key", error: nil) {
            if choices.isEmpty {
                fields.note("ui-editor-keys-none")
            } else {
                let selected = if case .key(let id)? = snapshot.auth.first { id } else { "" }
                Dropdown(titleID: labelID, identifier: "editor-key", choices: choices, selected: selected, fills: true) { model.setKey($0) }
            }
        }
    }
}
