import RokanCore
import RokanKit
import SwiftUI

extension SecretPlatform {
    var symbol: Icon {
        switch self {
        case .cloudflare: .cloud
        case .aws: .hardDrives
        case .spaceship: .globe
        case .github: .code
        case .other: .key
        }
    }
}

struct AiSecrets: View {
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @Environment(\.filePicker) private var picker
    @State private var hovered: String?
    @FocusState private var focus: String?
    private var theme: Theme { settings.theme }

    var body: some View {
        PanelHeader(height: CGFloat(theme.metrics.h44)) {
            Text(SecretLabels.title).font(Font(theme.font(.title))).rokanTooltip(L("ui-tip-secrets"))
            Spacer(minLength: 0)
            Button(SecretLabels.importFile) { Task { await ai.importSecret(using: picker) } }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("ai-secret-import")
            Button { Task { await ai.editSecret() } } label: { Label(SecretLabels.new, icon: .plus) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("ai-secret-new")
                .padding(.trailing, theme.spacing(1))
        }
        if let path = ai.importedPath {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Label(SecretLabels.plainText + " · " + URL(fileURLWithPath: path).lastPathComponent,
                      icon: .warning)
                    .foregroundStyle(theme.color(.textAlert)).lineLimit(1).truncationMode(.middle).rokanTooltip(path, when: .truncated)
                Spacer(minLength: 0)
                Button(SecretLabels.trash) { Task { await ai.trashImport() } }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    .accessibilityIdentifier("ai-secret-trash")
                IconButton(labelID: "ui-close", identifier: "ai-secret-close-notice") { ai.dismissImportNotice() }
            }.disabled(ai.saving)
        }
        columns(nil)
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .frame(height: CGFloat(theme.metrics.h28))
        ScrollView {
            LazyVStack(spacing: 0) {
                if ai.secrets.isEmpty { ListRow(text: SecretLabels.empty) }
                ForEach(ai.secrets, id: \.id) { row in
                    columns(row)
                        .frame(height: CGFloat(theme.metrics.h32))
                        .background(ai.secretSelection == row.id ? theme.color(.selectionRow) : .clear)
                        .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                        .contentShape(Rectangle())
                        .onHover { over in
                            if over { hovered = row.id }
                            else if hovered == row.id { hovered = nil }
                        }
                }
            }.overlayScrollers()
        }
        .onMoveCommand { direction in
            if let id = ai.secrets.map(\.id).neighbour(of: ai.secretSelection ?? "", moving: direction, vertical: true) {
                ai.secretSelection = id
                focus = id
            }
        }
    }

    private func columns(_ row: PlatformSecretRow?) -> some View {
        let unit = theme.spacing(6)
        return HStack(spacing: theme.spacing(1)) {
            Button { ai.secretSelection = row?.id } label: {
                HStack(spacing: theme.spacing(1)) {
                    Text(row?.name ?? SecretLabels.name).rokanTooltip(row?.name ?? "", when: .truncated)
                        .font(row == nil ? nil : Font(theme.font(.mono)))
                        .frame(maxWidth: .infinity, alignment: .leading)
                    Group {
                        if let row {
                            Label(row.platform.label, icon: row.platform.symbol).rokanTooltip(row.platform.label, when: .truncated)
                        } else { Text(SecretLabels.platform) }
                    }.frame(width: unit * 4, alignment: .leading)
                    Text(row.map { String($0.vars.count) } ?? SecretLabels.variables)
                        .frame(width: unit * 3, alignment: .leading)
                    Text(row.map { $0.lastUsedAt.map { AiCalls.time($0, seconds: false) } ?? "—" } ?? L("ui-ai-last"))
                        .frame(width: unit * 3, alignment: .leading)
                    Text(row.map { String($0.keyCount) } ?? SecretLabels.keyCount)
                        .frame(width: unit * 5, alignment: .trailing)
                }.contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(row == nil)
            .focused($focus, equals: row?.id)
            .accessibilityIdentifier("ai-secret-\(row?.id ?? "header")")
            .accessibilityAddTraits(row != nil && ai.secretSelection == row?.id ? .isSelected : [])
            HStack(spacing: theme.spacing(1)) {
                if let row {
                    IconButton(icon: .pencilSimple, boxed: true, labelID: "ui-menu-edit", identifier: "ai-secret-edit-\(row.id)") {
                        Task { await ai.editSecret(row) }
                    }
                    IconButton(icon: .trash, boxed: true, labelID: "ui-delete", identifier: "ai-secret-delete-\(row.id)") {
                        Task { await ai.deleteSecret(row, using: confirmer) }
                    }
                }
            }.frame(width: unit * 2)
                .rowActions(row != nil && (hovered == row?.id || ai.secretSelection == row?.id))
        }
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(2))
    }
}

struct AiSecretInspector: View {
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var controls
    @Environment(\.pasteboard) private var board
    private var theme: Theme { settings.theme }

    var body: some View {
        if let row = ai.selectedSecret {
            VStack(spacing: 0) {
                PanelHeader(height: CGFloat(theme.metrics.h44)) {
                    Image(icon: row.platform.symbol).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(row.platform.label)
                    Text(row.name).font(Font(theme.font(.mono, weight: .semibold))).lineLimit(1).rokanTooltip(row.name, when: .truncated)
                    Spacer(minLength: 0)
                    IconButton(icon: .pencilSimple, labelID: "ui-menu-edit", identifier: "ai-secret-inspector-edit") {
                        Task { await ai.editSecret(row) }
                    }
                    controls
                }.dockMoves()
                ScrollView {
                    VStack(spacing: 0) {
                        DetailGroup(title: SecretLabels.variables, meta: String(row.vars.count)) {
                            ForEach(row.vars, id: \.self) { name in variable(name, id: row.id) }
                                .onDisappear { ai.concealSecrets() }
                        }
                        DetailGroup(title: SecretLabels.note) {
                            Text(verbatim: row.note.isEmpty ? "—" : row.note)
                                .frame(maxWidth: .infinity, alignment: .leading).padding(theme.spacing(2))
                        }
                        let keys = ai.keys.filter { ai.validity[$0.id]?.active == true && $0.secretIds.contains(row.id) }
                        DetailGroup(title: SecretLabels.keyCount, meta: String(keys.count)) {
                            if keys.isEmpty { ListRow(text: "—") }
                            ForEach(keys, id: \.id) { key in
                                SecretGrantRow(name: key.name, tier: key.tier)
                            }
                            Text(L("ui-ai-secret-grant-note"))
                                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity, alignment: .leading).padding(theme.spacing(2))
                        }
                    }
                    .overlayScrollers(fade: .panel)
                }
                .background(theme.color(.panel))
            }
            .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
            .onDisappear { ai.concealSecrets() }
        }
    }

    private func variable(_ name: String, id: String) -> some View {
        let detail = ai.detail
        let value = ai.visibleValue(name)
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                Text(verbatim: name).font(Font(theme.font(.mono))).lineLimit(1).truncationMode(.middle).rokanTooltip(name, when: .truncated)
                Spacer(minLength: 0)
                Button(value == nil ? SecretLabels.show : SecretLabels.hide) { ai.toggleSecret(name, id: id, detail: detail) }
                    .fixedSize()
                    .accessibilityIdentifier("ai-secret-show-" + name)
                Button(SecretLabels.copy) { ai.copySecret(name, id: id, detail: detail, to: board) }
                    .fixedSize()
                    .accessibilityIdentifier("ai-secret-copy-" + name)
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .accessibilityElement(children: .contain).accessibilityLabel(name)
            Text(verbatim: value ?? "•••")
                .font(Font(theme.font(.mono))).privacySensitive().accessibilityHidden(true)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(theme.spacing(2))
    }
}

private struct SecretGrantRow: View {
    let name: String
    let tier: Tier
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Image(icon: .key).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
            Text(name).lineLimit(1).rokanTooltip(name, when: .truncated)
            Spacer(minLength: 0)
            Mark(text: tier.permission).fixedSize()
        }
        .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h28))
    }
}

struct SecretGrantList: View {
    let grants: [SecretGrant]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(grants.indices, id: \.self) { index in
                    SecretGrantRow(name: grants[index].name, tier: grants[index].tier)
                }
            }.overlayScrollers()
        }
        .frame(height: min(CGFloat(grants.count) * CGFloat(theme.metrics.h28), CGFloat(theme.metrics.dockMin)))
        .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
    }
}
