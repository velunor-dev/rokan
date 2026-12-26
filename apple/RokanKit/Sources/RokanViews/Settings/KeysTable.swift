// Key inventory and known-host trust records. Withhold root changes until password protection is known.
// KeyTable.minWidth also controls detail placement, so it must match the columns that never hide.
import RokanCore
import RokanKit
import SwiftUI

struct KeyCards: View {
    let security: SecurityModel
    let changeRoot: () -> Void
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let lock = app.lock
        let saved = settings.snapshot.recoverySaved
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        HStack(spacing: 0) {
            let protection = lock.passwordUnknown ? nil : L(lock.password ? "ui-keys-root-protected" : "ui-keys-root-unprotected")
            card(L("ui-keys-root"), [L("ui-keys-root-stored"), protection].compactMap { $0 }.joined(separator: " · ")) {
                Button(L("ui-root-change-title"), action: changeRoot)
                    .disabled(lock.passwordUnknown)
                    .accessibilityIdentifier("keys-change-root")
            }
            Divider()
            card(L("ui-security-recovery"), L(SecurityModel.recoveryStatus(saved))) {
                Button(L(SecurityModel.Sheet.recovery.openID)) { security.open(.recovery) }
                    .disabled(!SecurityModel.canShowRecovery(lock))
                    .accessibilityIdentifier("keys-recovery-show")
            }
        }
        .fixedSize(horizontal: false, vertical: true)
        .background(theme.color(.panel), in: shape)
        .overlay(shape.strokeBorder(theme.color(.separator)))
    }

    private func card(_ title: String, _ note: String, @ViewBuilder action: () -> some View) -> some View {
        let theme = settings.theme
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: theme.spacing(1)) {
                labels(title, note)
                action()
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                labels(title, note)
                action()
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        .padding(theme.spacing(2))
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func labels(_ title: String, _ note: String) -> some View {
        VStack(alignment: .leading, spacing: settings.theme.spacing(0)) {
            Text(title).foregroundStyle(settings.theme.color(.textTertiary))
            Text(note).foregroundStyle(settings.theme.color(.text)).lineLimit(1).rokanTooltip(note, when: .truncated)
        }
        .font(Font(settings.theme.font(.small)))
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

func fitting<Column: Hashable>(_ columns: [(id: Column, width: CGFloat)], hiding order: [Column], in available: CGFloat, gap: CGFloat) -> Set<Column> {
    var shown = Set(columns.map(\.id))
    let need = { columns.filter { shown.contains($0.id) }.reduce(-gap) { $0 + $1.width + gap } }
    for column in order where need() > available {
        shown.remove(column)
    }
    return shown
}

enum KeyColumn: Hashable {
    case name, kind, fingerprint, usedBy, state, created, actions
}

struct KeyTable: View {
    let model: KeysModel
    @Environment(SettingsStore.self) private var settings
    @State private var width: CGFloat = 0
    @State private var hovered: String?

    static func widths(_ theme: Theme) -> [(id: KeyColumn, width: CGFloat)] {
        let unit = CGFloat(theme.metrics.h28)
        return [
            (.name, unit * 4), (.kind, unit * 4.5), (.fingerprint, unit * 4), (.usedBy, unit * 3), (.state, unit * 4.5), (.created, unit * 3),
            (.actions, CGFloat(theme.metrics.h24) * 2 + theme.spacing(1)),
        ]
    }

    static let hiding: [KeyColumn] = [.created, .usedBy, .kind, .fingerprint]

    static func minWidth(_ theme: Theme) -> CGFloat {
        let kept = widths(theme).filter { !hiding.contains($0.id) }
        return kept.reduce(theme.spacing(3) * CGFloat(kept.count - 1) + theme.spacing(3) * 2) { $0 + $1.width }
    }

    private var shown: Set<KeyColumn> {
        let theme = settings.theme
        return fitting(Self.widths(theme), hiding: Self.hiding, in: width - theme.spacing(3) * 2, gap: theme.spacing(3))
    }

    var body: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        if !model.snapshot.keys.isEmpty {
            VStack(spacing: 0) {
                columns(
                    Text(L("ui-key-name")), Text(L("ui-key-algorithm")), Text(L("ui-key-fingerprint")).rokanTooltip(L("ui-tip-col-fingerprint")), Text(L("ui-key-related")),
                    Text(L("ui-key-state")), Text(L("ui-key-created")), Color.clear.accessibilityHidden(true)
                )
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .frame(height: CGFloat(theme.metrics.h28))
                .accessibilityElement(children: .combine)
                .accessibilityAddTraits(.isHeader)
                ForEach(model.snapshot.keys, id: \.id) { row in keyRow(row) }
            }
            .background(theme.color(.panel), in: shape)
            .overlay(shape.strokeBorder(theme.color(.separator)))
            .clipShape(shape)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        }
    }

    private func columns(
        _ name: some View, _ kind: some View, _ fingerprint: some View, _ usedBy: some View, _ state: some View, _ created: some View,
        _ actions: some View
    ) -> some View {
        let theme = settings.theme
        let unit = CGFloat(theme.metrics.h28)
        let shown = shown
        return HStack(spacing: theme.spacing(3)) {
            name.frame(minWidth: unit * 4, maxWidth: .infinity, alignment: .leading)
            if shown.contains(.kind) { kind.frame(width: unit * 4.5, alignment: .leading) }
            if shown.contains(.fingerprint) { fingerprint.frame(minWidth: unit * 4, maxWidth: .infinity, alignment: .leading) }
            if shown.contains(.usedBy) { usedBy.frame(minWidth: unit * 3, maxWidth: .infinity, alignment: .leading) }
            state.frame(width: unit * 4.5, alignment: .leading)
            if shown.contains(.created) { created.frame(width: unit * 3, alignment: .leading) }
            actions.frame(width: CGFloat(theme.metrics.h24) * 2 + theme.spacing(1), alignment: .trailing)
        }
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(3))
    }

    private func keyRow(_ row: KeyRow) -> some View {
        let theme = settings.theme
        let selected = model.snapshot.selected?.id == row.id
        let ink: ThemeColorName = switch row.stateTone {
        case .normal: .textSecondary
        case .muted: .textTertiary
        case .warning: .statusWarn
        }
        let identifier = KeysModel.identifier(row)
        let usedBy = KeysModel.usedBy(row.usedBy)
        return columns(
            Button { model.select(row.id) } label: {
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: .key)
                        .glyph(theme.spacing(3))
                        .foregroundStyle(theme.color(.textTertiary))
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 0) {
                        Text(row.name).font(Font(theme.font(.body))).truncationMode(.middle).rokanTooltip(row.name, when: .truncated)
                        Text(row.source).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(row.source, when: .truncated)
                    }
                }
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier(identifier)
            .accessibilityAddTraits(selected ? .isSelected : []),
            Text(row.kind).rokanTooltip(row.kind, when: .truncated),
            Text(row.fingerprint).font(Font(theme.font(.mono))).truncationMode(.middle).rokanTooltip(row.fingerprint, when: .truncated),
            Text(usedBy).truncationMode(.tail).rokanTooltip(usedBy, when: .truncated),
            HStack(spacing: theme.spacing(1)) {
                if row.stateTone == .warning {
                    Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                Text(row.state)
            }
            .foregroundStyle(theme.color(ink))
            .rokanTooltip(row.stateTip ?? ""),
            Text(row.created).numeric().rokanTooltip(row.created, when: .truncated),
            actions(row).rowActions(selected || hovered == row.id)
        )
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .frame(height: CGFloat(theme.metrics.h40))
        .onHover { hovered = $0 ? row.id : nil }
        .background(theme.color(selected ? .selectionRow : .panel))
        .contentShape(Rectangle())
        .onTapGesture { model.select(row.id) }
        .rokanContextMenu(L("ui-keys-tab")) {
            MenuEntry(title: L("ui-key-copy"), icon: .copy) { model.copy(row) }
            KeyMenu.entries(model, row)
        }
        .accessibilityElement(children: .contain)
    }

    private func actions(_ row: KeyRow) -> some View {
        let theme = settings.theme
        let identifier = KeysModel.identifier(row)
        return HStack(spacing: theme.spacing(1)) {
            IconButton(
                icon: .copy, color: .textSecondary, boxed: true, labelID: "ui-key-copy",
                identifier: "\(identifier)-copy"
            ) { model.copy(row) }
            .rokanTooltip(L("ui-key-copy"))
            KeyMenu(model: model, row: row)
        }
    }
}

struct KeyMenu: View {
    let model: KeysModel
    let row: KeyRow
    @Environment(SettingsStore.self) private var settings

    static func entries(_ model: KeysModel, _ row: KeyRow) -> [MenuEntry] {
        [
            MenuEntry(title: L("ui-key-rename") + "…", icon: .pencilSimple, enabled: !model.busy, identifier: "\(KeysModel.identifier(row))-rename") {
                model.select(row.id)
                model.open(.rename)
            },
            MenuEntry(title: L("ui-key-delete") + "…", icon: .trash, enabled: !model.busy, danger: true, identifier: "\(KeysModel.identifier(row))-delete") {
                Task {
                    model.select(row.id)
                    await model.delete()
                }
            },
        ]
    }

    var body: some View {
        RokanMenu { Self.entries(model, row) } label: {
            Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall)).frame(width: CGFloat(settings.theme.metrics.h24), height: CGFloat(settings.theme.metrics.h24))
        }
        .accessibilityLabel(L("ui-more"))
        .accessibilityIdentifier("\(KeysModel.identifier(row))-more")
        .rokanTooltip(L("ui-more"))
    }
}

struct KnownHostsList: View {
    let model: KeysModel
    let query: String
    @Environment(SettingsStore.self) private var settings

    static func matches(_ row: KnownHostRow, query: String) -> Bool {
        query.isEmpty || ([row.authority, row.algorithm, row.fingerprint, row.added] + row.usedBy).contains { textMatches(haystack: $0, query: query) }
    }

    var body: some View {
        let theme = settings.theme
        let rows = model.snapshot.knownHosts.filter { Self.matches($0, query: query.trimmingCharacters(in: .whitespacesAndNewlines)) }
        if rows.isEmpty {
            EmptyPage(model.snapshot.knownHosts.isEmpty ? "ui-known-hosts-empty" : "ui-search-empty", identifier: "known-hosts-empty")
        } else {
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(2), verticalSpacing: theme.spacing(1)) {
                GridRow {
                    ForEach(["ui-known-host", "ui-import-address", "ui-known-host-type", "ui-key-fingerprint",
                             "ui-known-host-added", "ui-known-host-used-by"], id: \.self) { id in
                        Text(L(id)).rokanTooltip(id == "ui-key-fingerprint" ? L("ui-tip-col-fingerprint") : "")
                    }
                    Color.clear.frame(width: CGFloat(theme.metrics.h24), height: 1)
                }
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .accessibilityAddTraits(.isHeader)
                ForEach(rows, id: \.self) { row in
                    hostRow(row)
                    if let error = model.error(.removeHost(KeysModel.identifier(row))) {
                        ErrorText(text: error).gridCellColumns(7)
                    }
                }
            }
            .lineLimit(1)
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.text))
            .padding(theme.spacing(2))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(theme.color(.panel), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel)))
        }
    }

    private func hostRow(_ row: KnownHostRow) -> some View {
        let theme = settings.theme
        let identifier = KeysModel.identifier(row)
        let name = row.usedBy.first ?? row.host
        let usedBy = KeysModel.usedBy(row.usedBy)
        let actions = [
            MenuEntry(title: L("ui-copy-fingerprint"), icon: .copy) { model.copyFingerprint(row) },
            MenuEntry(title: L("ui-known-host-remove") + "…", icon: .trash, enabled: !model.busy, danger: true, identifier: "\(identifier)-remove") {
                Task { await model.removeKnownHost(row) }
            },
        ]
        return GridRow {
            Text(name).rokanTooltip(name, when: .truncated)
            Text(row.authority).font(Font(theme.font(.mono))).rokanTooltip(row.authority, when: .truncated)
            Text(row.algorithm).rokanTooltip(row.algorithm, when: .truncated)
            Text(row.fingerprint).font(Font(theme.font(.mono))).frame(maxWidth: .infinity, alignment: .leading).rokanTooltip(row.fingerprint, when: .truncated)
            Text(row.added).numeric().rokanTooltip(row.added, when: .truncated)
            Text(usedBy).rokanTooltip(usedBy, when: .truncated)
            if model.pending == .removeHost(identifier) {
                Spinner()
            } else {
                RokanMenu { actions } label: {
                    Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall)).frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
                }
                .accessibilityLabel(L("ui-more"))
                .accessibilityIdentifier("\(identifier)-more")
            }
        }
        .truncationMode(.middle)
        .contentShape(Rectangle())
        .rokanContextMenu(L("ui-known-hosts")) { actions }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}
