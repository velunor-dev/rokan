// Selected key and deployments. Only public material is exposed for copying. Use KeysModel's validated target.
import RokanCore
import RokanKit
import SwiftUI

struct KeyDetailView: View {
    let model: KeysModel
    let key: KeyDetail
    @Environment(SettingsStore.self) private var settings
    @Environment(\.clock) private var clock

    var body: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            if let row = model.snapshot.keys.first(where: { $0.id == key.id }) {
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: .key).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                    Text(key.name)
                        .font(Font(theme.font(.title)))
                        .foregroundStyle(theme.color(.textEmphasis))
                        .lineLimit(1).rokanTooltip(key.name, when: .truncated)
                        .accessibilityAddTraits(.isHeader)
                    Spacer()
                    IconButton(icon: .arrowClockwise, boxed: true, animateIcon: true, labelID: "ui-hosts-refresh", identifier: "key-refresh") {
                        Task { await model.enter() }
                    }
                    KeyMenu(model: model, row: row)
                }
                if model.pending == .delete { Spinner() }
                if let error = model.error(.delete) { ErrorText(text: error) }
                block("ui-keys-tab", rows: 5) {
                    KeyValueLine(title: L("ui-key-algorithm"), value: row.kind, identifier: "key-kind").modifier(ExpansionRow(index: 0))
                    KeyValueLine(title: L("ui-key-source"), value: row.source, identifier: "key-source").modifier(ExpansionRow(index: 1))
                    KeyValueLine(title: L("ui-key-used-by"), value: KeysModel.usedBy(key.usedBy), identifier: "key-users").modifier(ExpansionRow(index: 2))
                    KeyValueLine(title: L("ui-key-created"), value: row.created, identifier: "key-created").modifier(ExpansionRow(index: 3))
                    KeyValueLine(title: L("ui-key-private"), value: L("ui-key-no-export"), identifier: "key-private").modifier(ExpansionRow(index: 4))
                }
            }
            block("ui-key-public") {
                Text(key.publicKey)
                    .font(Font(theme.font(.mono)))
                    .foregroundStyle(theme.color(.text))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(theme.spacing(2))
                    .background(theme.color(.field), in: shape)
                    .accessibilityIdentifier("key-public")
                ActionButton(
                    "ui-key-copy", icon: .copy, identifier: "key-copy", busy: false, error: nil,
                    showsSuccess: model.copied.id == key.id
                ) {
                    model.copied.run(key.id, clock: clock) { model.copy() }
                }
            }
            block("ui-key-deploy-target") {
                HStack(spacing: theme.spacing(2)) {
                    Dropdown(
                        titleID: "ui-key-deploy-target", identifier: "key-deploy-target", choices: model.targetChoices,
                        selected: model.chosenTarget.map(KeysModel.value) ?? L("ui-key-deploy-target")
                    ) { model.pickTarget($0) }
                    .disabled(model.targetChoices.isEmpty)
                    ActionButton("ui-key-deploy", icon: nil, identifier: "key-deploy", busy: model.snapshot.busy, error: model.error(.deploy)) {
                        Task { await model.deploy() }
                    }
                    .disabled(!model.canDeploy)
                }
            }
            if !key.deployments.isEmpty {
                block("ui-key-deployments", rows: key.deployments.count) {
                    ForEach(key.deployments.indexed, id: \.element.id) { index, row in
                        deployment(row).modifier(ExpansionRow(index: index))
                    }
                }
            }
            let records = model.records(of: key.id)
            if !records.isEmpty {
                block("ui-keys-records", rows: records.count) {
                    ForEach(records.indexed, id: \.offset) { index, record in
                        HStack(alignment: .firstTextBaseline, spacing: theme.spacing(2)) {
                            Text(record.time)
                                .numeric()
                                .foregroundStyle(theme.color(.textTertiary))
                            Text(record.text)
                                .foregroundStyle(theme.color(.text))
                                .fixedSize(horizontal: false, vertical: true)
                            if record.failed {
                                Spacer(minLength: 0)
                                Text(L("ui-failed")).foregroundStyle(theme.color(.statusWarn)).fixedSize()
                            }
                        }
                        .font(Font(theme.font(.small)))
                        .modifier(ExpansionRow(index: index))
                    }
                }
                .accessibilityIdentifier("key-records")
            }
        }
    }

    private func block(_ titleID: String, rows: Int? = nil, @ViewBuilder content: () -> some View) -> some View {
        DetailGroup(title: L(titleID), monitor: false, expansionRows: rows) {
            VStack(alignment: .leading, spacing: settings.theme.spacing(2), content: content)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, settings.theme.spacing(2))
        }
    }

    private func deployment(_ row: DeploymentView) -> some View {
        let theme = settings.theme
        let identifier = KeysModel.identifier(row)
        return HStack(alignment: .top, spacing: theme.spacing(2)) {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                HStack(spacing: theme.spacing(2)) {
                    Text(row.name)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textEmphasis))
                    Text(row.target)
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
                DeploymentState(status: row.status)
                RevokeNotes(status: row.status)
                if let detail = row.status.detail {
                    Text(detail)
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                }
                Text(row.updated)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if let action = row.status.action {
                ActionButton(
                    EditorModel.actionLabel(action), icon: nil, identifier: "\(identifier)-action",
                    busy: model.pending == .deployment(row.id), error: model.error(.deployment(row.id))
                ) {
                    Task { await model.deploymentAction(row, action) }
                }
                .disabled(model.busy)
            }
            if let revoke = row.status.revokeAction {
                ActionButton(
                    EditorModel.revokeLabel(revoke), icon: nil, identifier: "\(identifier)-revoke", role: .destructive,
                    busy: model.pending == .revoke(row.id), error: model.error(.revoke(row.id))
                ) {
                    Task { await model.revoke(row) }
                }
                .disabled(model.busy)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}
