// Forwards for the saved connection, independent of the page filter. Observe the revision even for hidden rows.
// Auto-start writes immediately outside the connection draft, so cancelling the editor cannot undo it. Serialize
// toggles and block editing during a write to avoid saving an older value back. Use the editor origin to keep
// the host fixed and leave the page selection alone.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class EditorForwardsModel {
    let connection: String?
    let store: ForwardsStore
    private(set) var error: String?
    private(set) var saving = false

    init(connection: String?, store: ForwardsStore) {
        self.connection = connection
        self.store = store
    }

    var saved: Bool { connection != nil }

    var rows: [ForwardRow] {
        guard let connection else { return [] }
        _ = store.snapshot.revision
        return store.rows(for: connection)
    }

    func setAutoStart(_ id: String, _ on: Bool) async {
        guard !saving else { return }
        saving = true
        defer { saving = false }
        error = await store.setAutoStart(id, on).message
    }

    func add() {
        store.beginNew(origin: .editor, connection: connection)
    }

    func edit(_ id: String) {
        guard !saving else { return }
        store.beginEdit(id, origin: .editor)
    }
}

struct EditorForwards: View {
    @State private var model: EditorForwardsModel
    @Environment(SettingsStore.self) private var settings

    init(model: EditorForwardsModel) {
        _model = State(initialValue: model)
    }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(2)) {
                Text(L("ui-editor-section-forwards"))
                    .font(Font(theme.font(.body)).weight(.semibold))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityAddTraits(.isHeader)
                if model.saved {
                    Text(L("ui-editor-forwards-note"))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                }
            }
            if model.saved {
                let rows = model.rows
                if rows.isEmpty {
                    note(L("ui-editor-forwards-none"))
                } else {
                    Text(L("ui-forward-auto-start"))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .frame(maxWidth: .infinity, alignment: .trailing)
                        .padding(.trailing, theme.spacing(2) * 2)
                        .accessibilityHidden(true)
                }
                ForEach(rows, id: \.id) { row($0) }
                Button { model.add() } label: { Label(L("ui-editor-forwards-add"), icon: .plus) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .accessibilityIdentifier("editor-forward-add")
                if let error = model.error {
                    ErrorText(text: error, role: .small)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("editor-forwards-error")
                }
            } else {
                note(L("ui-editor-forwards-after-save"))
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editor-forwards")
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(Font(settings.theme.font(.body)))
            .foregroundStyle(settings.theme.color(.textTertiary))
    }

    private func row(_ row: ForwardRow) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                HStack(spacing: theme.spacing(2)) {
                    Text(row.title)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textEmphasis))
                    Text(ForwardTable.Coordinator.tag(row.kind))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .padding(.horizontal, theme.spacing(2))
                        .background(RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)).fill(theme.color(.panelRaised)))
                }
                HStack(spacing: theme.spacing(2)) {
                    Text(row.listen)
                    Image(icon: .arrowRight).glyph(CGFloat(theme.metrics.icon))
                        .foregroundStyle(theme.color(.textTertiary))
                        .accessibilityHidden(true)
                    Text(row.target)
                }
                .font(Font(theme.font(.mono)))
                .foregroundStyle(theme.color(.text))
            }
            .lineLimit(1)
            .truncationMode(.middle)
            .frame(maxWidth: .infinity, alignment: .leading)
            SavingToggle(title: L("ui-forward-auto-start"), on: row.autoStart) { await model.setAutoStart(row.id, $0) }
                .toggleStyle(RokanToggle())
                .labelsHidden()
                .disabled(model.saving)
                .accessibilityIdentifier("editor-forward-auto-\(row.id)")
            IconButton(icon: .pencilSimple, color: .textSecondary, labelID: "ui-host-action-edit", identifier: "editor-forward-edit-\(row.id)") {
                model.edit(row.id)
            }
            .disabled(model.saving)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editor-forward-\(row.id)")
    }
}
