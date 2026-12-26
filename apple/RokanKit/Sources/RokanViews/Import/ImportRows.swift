// Import preview rows and report. LazyVStack shares identities across ForEach blocks. Keep connection indexes,
// key IDs and skipped-entry IDs distinct or matching indexes can leave blank rows. Only rows with details need
// a second keyboard stop. Ignore key repeats so one press toggles once.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct ImportGrid {
    let check: CGFloat
    let gap: CGFloat
    let inset: CGFloat
    let cells: [CGFloat]

    init(_ theme: Theme, width: CGFloat) {
        check = CGFloat(theme.metrics.iconSmall)
        gap = theme.spacing(2)
        inset = theme.spacing(4)
        cells = [0.16, 0.17, 0.1, 0.14, 0.09].map { width * $0 }
    }

    var first: CGFloat { check + gap + cells[0] }
    var middle: CGFloat { cells.dropFirst().reduce(0, +) + gap * CGFloat(cells.count - 2) }
}

struct ImportColumns: View {
    let model: ImportModel
    let grid: ImportGrid
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let titles = ["ui-import-address", "hosts-column-user", "hosts-column-auth", "ui-editor-jump"]
        let (selected, ready) = (model.snapshot.summary.selected, model.snapshot.summary.ready)
        let all = Binding { ready > 0 && selected == ready } set: { model.importer.selectAll(on: $0) }
        HStack(spacing: grid.gap) {
            Checkbox(isOn: all, label: L("hosts-column-name"), identifier: "import-select-all",
                     enabled: !model.committing && ready > 0, mixed: selected > 0 && selected < ready)
                .frame(width: grid.first, alignment: .leading)
            ForEach(Array(titles.enumerated()), id: \.offset) { index, title in
                Text(L(title))
                    .frame(width: grid.cells[index + 1], alignment: .leading)
            }
            Text(L("hosts-column-status")).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(Font(theme.font(.small)).weight(.medium))
        .foregroundStyle(theme.color(.textTertiary))
        .lineLimit(1)
        .padding(.horizontal, grid.inset)
        .frame(height: CGFloat(theme.metrics.h28))
    }
}

struct ImportRows: View {
    let model: ImportModel
    let grid: ImportGrid
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let snapshot = model.snapshot
        LazyVStack(alignment: .leading, spacing: 0) {
            ForEach(Array(snapshot.sections.enumerated()), id: \.offset) { index, section in
                let folded = model.isFolded(section)
                ImportHeading(title: model.heading(section), folded: folded) { model.toggleSection(section) }
                    .accessibilityIdentifier("import-section-\(index)")
                Expansion(open: !folded, rows: section.rows.count + section.skipped.count, alignment: .leading, lazy: true) {
                    ForEach(section.rows.map { snapshot.rows[Int($0)] }.indexed, id: \.element.index) { index, row in
                        RowLine(model: model, row: row, grid: grid).modifier(ExpansionRow(index: index))
                    }
                    ForEach(section.skipped.map { (id: "import-skipped-\($0)", row: snapshot.skipped[Int($0)]) }.indexed, id: \.element.id) { index, skipped in
                        SkippedLine(skipped: skipped.row, grid: grid).accessibilityIdentifier(skipped.id)
                            .modifier(ExpansionRow(index: section.rows.count + index))
                    }
                }
            }
            if !snapshot.keys.isEmpty {
                ImportHeading(title: L("ui-import-keys"))
                ForEach(snapshot.keys, id: \.index.description) { key in
                    KeyLine(model: model, key: key)
                }
            }
        }
    }
}

private struct ImportHeading: View {
    let title: String
    var folded = false
    var toggle: (@MainActor () -> Void)?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Button {
            toggle?()
        } label: {
            HStack(spacing: theme.spacing(1)) {
                if toggle != nil {
                    DisclosureCaret(open: !folded, size: CGFloat(theme.metrics.caption))
                }
                Text(title).lineLimit(1)
            }
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textTertiary))
            .padding(.horizontal, theme.spacing(4))
            .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h28), alignment: .leading)
            .background(theme.color(.panel))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(toggle == nil)
        .hairlineBelow(theme)
        .accessibilityAddTraits(.isHeader)
        .accessibilityValue(toggle == nil ? "" : L(folded ? "ui-group-expand" : "ui-group-collapse"))
    }
}

private struct SkippedLine: View {
    let skipped: SkippedRow
    let grid: ImportGrid
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: grid.gap) {
            Toggle(isOn: .constant(false)) { Text(skipped.name) }
                .toggleStyle(RokanCheckbox())
                .disabled(true)
                .frame(width: grid.first, alignment: .leading)
            Text(skipped.origin)
                .font(Font(theme.font(.mono)))
                .truncationMode(.middle)
                .frame(width: grid.middle, alignment: .leading)
            Text(skipped.reason)
                .lineLimit(nil)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.textTertiary))
        .lineLimit(1)
        .tableRow(theme)
        .accessibilityElement(children: .combine)
    }
}

private struct Hairline: ViewModifier {
    let theme: Theme
    @Environment(\.displayScale) private var displayScale

    func body(content: Content) -> some View {
        content.overlay(alignment: .bottom) {
            Rectangle().fill(theme.color(.hairline)).frame(height: CGFloat(theme.metrics.separator) / displayScale)
        }
    }
}

extension View {
    fileprivate func hairlineBelow(_ theme: Theme) -> some View { modifier(Hairline(theme: theme)) }

    fileprivate func tableRow(_ theme: Theme) -> some View {
        padding(.horizontal, theme.spacing(4))
            .frame(minHeight: CGFloat(theme.metrics.h32))
            .hairlineBelow(theme)
    }
}

struct RowLine: View {
    let model: ImportModel
    let row: ImportRow
    let grid: ImportGrid
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let ticked = ImportModel.checked(row)
        let checked = Binding { ticked } set: { model.importer.setSelected(index: row.index, on: $0) }
        let detailed = !row.details.isEmpty
        VStack(alignment: .leading, spacing: 0) {
            line(theme, checked: checked, ticked: ticked)
            if model.isOpen(row) {
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    ForEach(Array(row.details.enumerated()), id: \.offset) { _, text in
                        Text(text).fixedSize(horizontal: false, vertical: true)
                    }
                }
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary))
                .padding(.leading, grid.check + grid.gap)
                .padding(.bottom, theme.spacing(2))
                .accessibilityElement(children: .contain)
                .accessibilityIdentifier("\(ImportModel.identifier(row))-details")
            }
        }
        .padding(.horizontal, grid.inset)
        .hairlineBelow(theme)
        .focusable(detailed, interactions: .activate)
        .onKeyPress(keys: [.space, .return], phases: .down) { _ in
            guard detailed else { return .ignored }
            model.toggleDetails(row)
            return .handled
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(ImportModel.identifier(row))
        .accessibilityActions {
            if detailed {
                Button(L(model.isOpen(row) ? "ui-import-hide-details" : "ui-import-show-details")) { model.toggleDetails(row) }
            }
        }
    }

    private func line(_ theme: Theme, checked: Binding<Bool>, ticked: Bool) -> some View {
        HStack(spacing: grid.gap) {
            Toggle(isOn: checked) {
                Text(row.name)
                    .fontWeight(ticked ? .medium : nil)
                    .foregroundStyle(theme.color(ticked ? .textEmphasis : .textTertiary))
            }
            .toggleStyle(RokanCheckbox())
            .disabled(!row.selectable)
            .accessibilityIdentifier("\(ImportModel.identifier(row))-check")
            .frame(width: grid.first, alignment: .leading)
            Text(ImportModel.address(row))
                .font(Font(theme.font(.mono)))
                .frame(width: grid.cells[1], alignment: .leading)
            Text(row.user.isEmpty ? "—" : row.user)
                .font(Font(theme.font(.mono)))
                .frame(width: grid.cells[2], alignment: .leading)
            Text(row.auth)
                .truncationMode(.middle)
                .rokanTooltip(row.auth, when: .truncated)
                .frame(width: grid.cells[3], alignment: .leading)
            let jump = row.jump.joined(separator: " → ")
            Text(jump.isEmpty ? "—" : jump)
                .rokanTooltip(jump, when: .truncated)
                .frame(width: grid.cells[4], alignment: .leading)
            Text(row.status)
                .lineLimit(nil)
                .fixedSize(horizontal: false, vertical: true)
                .foregroundStyle(theme.color(ImportModel.statusColor(row)))
                .frame(maxWidth: .infinity, alignment: .leading)
                .rokanTooltip(row.help)
                .accessibilityLabel(row.help)
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.textSecondary))
        .lineLimit(1)
        .frame(minHeight: CGFloat(theme.metrics.h32))
    }
}

private struct KeyLine: View {
    let model: ImportModel
    let key: ImportKeyRow
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        @Bindable var buffer = model.passphrase(key.index)
        let theme = settings.theme
        let ticked = Binding { key.import } set: { model.setKeyImport(key, on: $0) }
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(2)) {
                Checkbox(isOn: ticked, label: key.path ?? "", identifier: "import-key-\(key.index)-import", enabled: ImportModel.keyCheckable(key))
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .leading)
                Text(key.state)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(key.usable ? .textSecondary : .statusWarn))
            }
            .frame(minHeight: CGFloat(theme.metrics.h32))
            if ImportModel.showsPassphrase(key) {
                TextInput(
                    "ui-import-passphrase", text: $buffer.value, identifier: "import-key-\(key.index)-passphrase", secure: true,
                    placeholder: key.passphraseSet ? L("ui-editor-password-saved") : ""
                ) { model.commitPassphrase(key.index) }
                .frame(width: CGFloat(theme.metrics.sheetWidth) / 2)
                .padding(.bottom, theme.spacing(2))
            }
        }
        .tableRow(theme)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("import-key-\(key.index)")
    }
}

struct ImportReport: View {
    let report: ReportView
    @Environment(SettingsStore.self) private var settings

    static func counts(_ report: ReportView) -> [(name: String, text: String)] {
        [
            ("created", labelCount(id: "ui-import-create-n", n: report.created)),
            ("overwritten", labelCount(id: "ui-import-overwrite-n", n: report.overwritten)),
            ("keys", labelCount(id: "ui-import-keys-n", n: report.keys)),
        ]
    }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(3)) {
            HStack(spacing: theme.spacing(4)) {
                ForEach(Self.counts(report), id: \.name) { name, text in
                    Text(text)
                        .foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityIdentifier("import-report-\(name)")
                }
            }
            list("ui-import-password-failed", report.passwordFailed, identifier: "import-report-password-failed")
            list("ui-import-warnings", report.warnings, identifier: "import-report-warnings")
        }
        .font(Font(theme.font(.body)))
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("import-report")
    }

    @ViewBuilder private func list(_ titleID: String, _ entries: [ReportEntry], identifier: String) -> some View {
        let theme = settings.theme
        if !entries.isEmpty {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(L(titleID))
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityAddTraits(.isHeader)
                ForEach(entries, id: \.id) { entry in
                    HStack(alignment: .firstTextBaseline, spacing: theme.spacing(2)) {
                        Text(entry.name).foregroundStyle(theme.color(.text))
                        Text(entry.reason)
                            .font(Font(theme.font(.small)))
                            .foregroundStyle(theme.color(.statusWarn))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier(identifier)
        }
    }
}
