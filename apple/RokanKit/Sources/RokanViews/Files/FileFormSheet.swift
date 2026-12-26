// Move and permission forms for the file browser. Preserve the distinction between mixed and cleared bits.
// FilesPanelModel owns the change mask and decides which rows remain safe to retry after a partial move.
import RokanCore
import RokanKit
import SwiftUI

struct FileFormSheet: View {
    let form: FilesPanelModel.Form
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(FilesStore.self) private var files
    @Environment(\.displayScale) private var displayScale

    private static let rows: [(id: String, label: String, shift: UInt32)] = [
        ("owner", "ui-files-mode-owner", 6), ("group", "ui-files-mode-group", 3), ("others", "ui-files-mode-others", 0),
    ]
    private static let columns: [(id: String, label: String, bit: UInt32)] = [
        ("read", "ui-files-mode-read", 4), ("write", "ui-files-mode-write", 2), ("execute", "ui-files-mode-execute", 1),
    ]

    var body: some View {
        let theme = settings.theme
        let model = window.files
        let moving = form.kind == .move
        let name = moving ? "files-move" : "files-mode"
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: theme.spacing(3)) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    Text(L(moving ? "ui-files-move-action" : "ui-files-mode-title"))
                        .font(Font(theme.font(.dialogTitle)))
                        .foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityAddTraits(.isHeader)
                    Text(form.subject)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                if moving { destination } else { permissions }
            }
            .disabled(model.formBusy)
            .padding(theme.spacing(4))
            Rectangle()
                .fill(theme.color(.separator))
                .frame(height: CGFloat(theme.metrics.separator) / displayScale)
            HStack(spacing: theme.spacing(2)) {
                Spacer()
                Button(L("ui-cancel")) { model.cancelForm() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(model.formBusy)
                    .accessibilityIdentifier("\(name)-cancel")
                ActionButton(
                    moving ? "ui-files-move-action" : "ui-files-mode-apply", icon: nil, identifier: "\(name)-apply",
                    busy: model.formBusy, error: nil
                ) {
                    let files = files
                    let work = moving ? model.commitMove(store: files) : model.commitMode(store: files)
                    if let work { Task { await work() } }
                }
                .disabled(form.rows.isEmpty || (!moving && model.invalidOctal))
                .keyboardShortcut(.defaultAction)
                .buttonStyle(RokanButtonStyle(kind: .primary))
            }
            .padding(.horizontal, theme.spacing(4))
            .padding(.vertical, theme.spacing(2))
        }
        .frame(width: CGFloat(theme.metrics.sheetWidth) * (!moving && Labels.shared.language == "ru" ? 0.625 : 0.5))
        .fixedSize(horizontal: false, vertical: true)
        .background(theme.color(.panel))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("\(name)-sheet")
    }

    private var destination: some View {
        let model = window.files
        return TextInput(
            "ui-files-move-to", text: Binding { model.moveDraft } set: { model.moveDraft = $0 }, identifier: "files-move-path",
            mono: true, error: model.formError, focusOnAppear: true
        )
    }

    private var permissions: some View {
        let theme = settings.theme
        let model = window.files
        return VStack(alignment: .leading, spacing: theme.spacing(3)) {
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(3), verticalSpacing: theme.spacing(2)) {
                ForEach(Self.rows, id: \.id) { row in
                    GridRow {
                        Text(L(row.label))
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.textSecondary))
                            .accessibilityHidden(true)
                        ForEach(Self.columns, id: \.id) { column in
                            let bit = column.bit << row.shift
                            Checkbox(
                                isOn: Binding { model.modeState(bit) == true } set: { model.setModeBit(bit, $0) },
                                label: L(column.label), identifier: "files-mode-\(row.id)-\(column.id)", mixed: model.modeState(bit) == nil
                            )
                            .accessibilityLabel(L(row.label) + " " + L(column.label))
                        }
                    }
                }
            }
            TextInput(
                "ui-files-mode-octal", text: Binding { model.octalText } set: { model.editOctal($0) }, identifier: "files-mode-octal",
                mono: true, error: model.formError
            )
            .frame(width: CGFloat(theme.metrics.sheetWidth) / 5)
        }
    }
}
