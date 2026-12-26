// Existing-file conflicts arrive as a queue. Key content, the apply-to-rest choice and each answer by the
// displayed conflict ID so late clicks cannot affect a new front. Metadata can arrive without changing that ID.
// The tick is dropped when the conflict stops offering the rest. Rust rejects obsolete answers. Only an explicit overwrite may replace a file. Cancel defers the conflict until reopened from its row.
import Observation
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class ConflictModel {
    private let store: TransfersStore
    private var ticked: String?

    init(store: TransfersStore) {
        self.store = store
    }

    var front: TransferConflict? { store.pendingConflict }

    var waiting: Int { Int(store.snapshot.conflictCount) - 1 }

    var download: Bool { front.flatMap { store.row($0.transfer) }?.direction == .download }

    func cancel(_ id: String) { store.deferConflict(id) }

    var line: String? {
        guard let front, let row = store.row(front.transfer) else { return nil }
        return "\(row.direction.label) · \(row.host)"
    }

    var offered: Bool { front.map { offerRest(others: $0.others, changed: $0.changed) } ?? false }

    var rest: Bool { offered && ticked == front?.id }

    func dropWithdrawnTick() {
        if !offered { ticked = nil }
    }

    static func title(_ conflict: TransferConflict) -> String {
        conflict.changed ? L("ui-transfers-conflict-changed") : L("ui-replace-title", ["name": conflict.name])
    }

    func tick(_ on: Bool, for conflict: String) {
        guard conflict == front?.id else { return }
        ticked = on ? conflict : nil
    }

    func answer(_ choice: ConflictChoice, for conflict: String) {
        store.resolve(conflict, choice, rest: rest && ticked == conflict)
    }
}

public struct ConflictView: View {
    private let maxHeight: CGFloat
    @State private var model: ConflictModel
    @Environment(SettingsStore.self) private var settings

    public init(store: TransfersStore, maxHeight: CGFloat) {
        self.maxHeight = maxHeight
        _model = State(initialValue: ConflictModel(store: store))
    }

    public var body: some View {
        let theme = settings.theme
        Group {
            if let conflict = model.front {
                ConflictBody(model: model, conflict: conflict, maxHeight: maxHeight)
                    .id(conflict.id)
            }
        }
        .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
        .floating()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-transfers-conflict")
    }
}

private struct ConflictBody: View {
    let model: ConflictModel
    let conflict: TransferConflict
    let maxHeight: CGFloat
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @Environment(SettingsStore.self) private var settings
    @FocusState private var cancelFocused: Bool

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            ScrollView {
                content
                    .padding(theme.spacing(4))
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                    .overlayScrollers()
            }
            .frame(height: max(min(contentHeight, maxHeight - footerHeight), 0))
            footer
                .padding([.horizontal, .bottom], theme.spacing(4))
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
        }
        .task { cancelFocused = true }
        .onChange(of: model.offered) { model.dropWithdrawnTick() }
        .cancelsOnEscape { model.cancel(conflict.id) }
    }

    private var content: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(4)) {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(ConflictModel.title(conflict))
                    .font(Font(theme.font(.dialogTitle)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityAddTraits(.isHeader)
                    .accessibilityIdentifier("transfers-conflict-title")
                if let line = model.line {
                    Text(line)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .accessibilityIdentifier("transfers-conflict-host")
                }
                let folder = conflict.target.lastIndex(of: "/").map { String(conflict.target[...$0]) } ?? conflict.target
                Text(conflict.changed ? conflict.name : L(model.download ? "ui-transfers-conflict-download-note" : "ui-transfers-conflict-upload-note", ["path": folder]))
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .accessibilityIdentifier("transfers-conflict-name")
                Text(conflict.target)
                    .font(Font(theme.font(.mono)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .accessibilityIdentifier("transfers-conflict-target")
            }
            if !conflict.existing.isEmpty || !conflict.incoming.isEmpty {
                Grid(alignment: .leading, horizontalSpacing: theme.spacing(3), verticalSpacing: theme.spacing(1)) {
                    if !conflict.existing.isEmpty {
                        side(L("ui-transfers-conflict-existing"), conflict.existing, identifier: "transfers-conflict-existing")
                    }
                    if !conflict.incoming.isEmpty {
                        side(L(model.download ? "ui-transfers-conflict-download" : "ui-transfers-conflict-incoming"), conflict.incoming, identifier: "transfers-conflict-incoming")
                    }
                }
                .font(Font(theme.font(.body)))
            }
            if model.offered {
                let id = conflict.id
                Checkbox(
                    isOn: Binding(get: { model.rest }, set: { model.tick($0, for: id) }), label: L("ui-transfers-conflict-rest"),
                    identifier: "transfers-conflict-rest"
                )
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func side(_ label: String, _ value: String, identifier: String) -> some View {
        let theme = settings.theme
        return GridRow {
            Text(label)
                .foregroundStyle(theme.color(.textSecondary))
            Text(value)
                .foregroundStyle(theme.color(.text))
                .accessibilityIdentifier(identifier)
        }
    }

    private var footer: some View {
        let theme = settings.theme
        let id = conflict.id
        return HStack(spacing: theme.spacing(2)) {
            if model.waiting > 0 {
                Text(labelCount(id: "ui-transfers-conflict-more", n: UInt32(model.waiting)))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityIdentifier("transfers-conflict-more")
            }
            Spacer()
            Button(L("ui-transfers-conflict-skip")) { model.answer(.skip, for: id) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("transfers-conflict-skip")
            Button(L("ui-cancel")) { model.cancel(id) }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .focusRing(true, theme: theme, radius: CGFloat(theme.metrics.radius))
                .focusable(interactions: .activate)
                .focused($cancelFocused)
                .accessibilityIdentifier("transfers-conflict-cancel")
            Button(L("ui-transfers-replace"), role: .destructive) { model.answer(.overwrite, for: id) }
                .buttonStyle(RokanButtonStyle(kind: .danger))
                .padding(.leading, theme.spacing(5) - theme.spacing(2))
                .accessibilityIdentifier("transfers-conflict-overwrite")
        }
        .font(Font(theme.font(.body)))
    }
}
