// Connection import sheet and per-presentation model. Rust holds a single batch, keeps the shown source and path and
// discards the preview when either changes. Show it only for the form that this sheet began. Use the same captured
// target for access approval and commit.
// Return belongs to row details during preview, never to commit.
//
// Take each key's passphrase on field commit or before importing. Drop unsent text on reread, deselection or exit.
// Always close the Rust batch on exit. Defer cleanup until an active read or commit finishes.
// See ImportStore.settled for shutdown coordination.
import RokanCore
import RokanKit
import SwiftUI
import UniformTypeIdentifiers

@MainActor @Observable final class ImportModel {
    enum Pending {
        case read, commit
    }

    let importer: ImportStore
    private(set) var pending: Pending?
    private var form: UInt64?
    private(set) var opened: Set<UInt32> = []
    private(set) var folded: Set<String> = []
    private(set) var targetSelection = "keep"
    var newGroupName = ""
    @ObservationIgnored private var passphrases: [UInt32: SecretBuffer] = [:]
    @ObservationIgnored private let window: WindowState
    @ObservationIgnored private let picker: any FilePicker
    @ObservationIgnored private var closed = false

    init(importer: ImportStore, window: WindowState, picker: any FilePicker) {
        self.importer = importer
        self.window = window
        self.picker = picker
    }

    static func title(_ kind: SourceKind) -> String {
        switch kind {
        case .sshConfig: L("ui-import-source-ssh")
        case .finalShell: "FinalShell"
        case .csv: L("ui-import-source-csv")
        case .json: "JSON"
        }
    }

    static func identifier(_ kind: SourceKind) -> String {
        switch kind {
        case .sshConfig: "import-source-ssh"
        case .finalShell: "import-source-finalshell"
        case .csv: "import-source-csv"
        case .json: "import-source-json"
        }
    }

    static func picking(_ kind: SourceKind) -> (directory: Bool, types: [UTType]) {
        switch kind {
        case .sshConfig: (false, [])
        case .finalShell: (true, [])
        case .csv: (false, [.commaSeparatedText])
        case .json: (false, [.json])
        }
    }

    static func identifier(_ row: ImportRow) -> String { "import-row-\(row.index)" }
    static func checked(_ row: ImportRow) -> Bool { row.action != .skip }
    static func address(_ row: ImportRow) -> String { "\(row.host):\(row.port)" }
    static func keyCheckable(_ key: ImportKeyRow) -> Bool { key.path != nil && key.usable }
    static func showsPassphrase(_ key: ImportKeyRow) -> Bool { key.encrypted && key.import }

    static func statusColor(_ row: ImportRow) -> ThemeColorName {
        row.action == .skip ? .textTertiary : .textSecondary
    }

    func isOpen(_ row: ImportRow) -> Bool { opened.contains(row.index) }

    func toggleDetails(_ row: ImportRow) {
        if opened.remove(row.index) == nil { opened.insert(row.index) }
    }

    var snapshot: ImportSnapshot { importer.snapshot }
    var error: String? { importer.error ?? snapshot.error }
    var notice: String? { snapshot.notice }
    var reading: Bool { pending == .read || snapshot.step == .reading }
    var committing: Bool { pending == .commit || snapshot.committing }
    var busy: Bool { reading || committing }
    var canChoose: Bool { !closed && form != nil && !busy }
    var showsPreview: Bool { form == snapshot.form && [.preview, .committing, .done].contains(snapshot.step) }
    var canCommit: Bool { !closed && snapshot.step == .preview && !busy && (targetSelection != "new" || !newGroupName.isEmpty) }

    func begin() async {
        guard !closed else { return }
        await importer.begin()
        guard !closed else { return }
        form = snapshot.form
        if snapshot.error == nil { await read(window.importSource ?? snapshot.kind) }
    }

    var sourceChoices: [Choice<SourceKind>] {
        snapshot.sources.map { Choice(value: $0.kind, title: Self.title($0.kind), identifier: Self.identifier($0.kind)) }
    }

    var kind: SourceKind { form == nil ? window.importSource ?? snapshot.kind : snapshot.kind }

    func choose() async {
        guard canChoose else { return }
        let kind = kind
        let picking = Self.picking(kind)
        guard let path = await picker.pick(directory: picking.directory, types: picking.types) else { return }
        await read(kind, path: path)
    }

    func read(_ kind: SourceKind, path: String? = nil) async {
        guard canChoose, path != nil || kind != self.kind || !showsPreview else { return }
        clearPassphrases()
        opened = []
        pending = .read
        defer { pending = nil }
        await importer.read(kind: kind, path: path)
    }

    func heading(_ section: ImportSection) -> String {
        let group = kind == .sshConfig ? (section.group as NSString).abbreviatingWithTildeInPath : section.group
        return L("ui-import-section", ["group": group.isEmpty ? L("ui-group-none") : group, "n": "\(section.rows.count + section.skipped.count)"])
    }

    func isFolded(_ section: ImportSection) -> Bool { folded.contains(section.group) }

    func toggleSection(_ section: ImportSection) {
        if folded.remove(section.group) == nil { folded.insert(section.group) }
    }

    var duplicates: String? { snapshot.summary.duplicates.map { "\($0)" } }

    var duplicateChoices: [Choice<String>] {
        let mixed = duplicates == "mixed"
            ? [Choice(value: "mixed", title: L("ui-import-duplicates-mixed"), identifier: "import-duplicates-mixed", enabled: false)] : []
        return [
            Choice(value: "skip", title: L("ui-import-duplicates-skip"), identifier: "import-duplicates-skip"),
            Choice(value: "overwrite", title: L("ui-import-overwrite"), identifier: "import-duplicates-overwrite"),
        ] + mixed
    }

    var targetChoices: [Choice<String>] {
        [Choice(value: "keep", title: L("ui-import-target-keep"), identifier: "import-target-keep")]
            + snapshot.groups.map { Choice(value: $0.id, title: $0.title, identifier: "import-target-\($0.id)") }
            + [Choice(value: "new", title: L("ui-import-target-new"), identifier: "import-target-new")]
    }

    func chooseTarget(_ value: String) {
        targetSelection = value
    }

    var target: ImportTarget {
        switch targetSelection {
        case "keep": .keep
        case "new": .new(name: newGroupName)
        default: .existing(id: targetSelection)
        }
    }

    func passphrase(_ index: UInt32) -> SecretBuffer {
        if let buffer = passphrases[index] { return buffer }
        let buffer = SecretBuffer()
        passphrases[index] = buffer
        return buffer
    }

    func setKeyImport(_ key: ImportKeyRow, on: Bool) {
        if !on { passphrases[key.index]?.clear() }
        importer.setKeyImport(index: key.index, import: on)
    }

    func commitPassphrase(_ index: UInt32) {
        if let secret = passphrases[index]?.take() { importer.setPassphrase(index: index, passphrase: secret) }
    }

    private func clearPassphrases() {
        for buffer in passphrases.values { buffer.clear() }
    }

    func commit(using prompt: any Confirmer) async {
        guard canCommit else { return }
        let destination = target
        pending = .commit
        defer { pending = nil }
        await importer.commit(target: destination, using: prompt) {
            guard !closed else { return false }
            for index in passphrases.keys.sorted() { commitPassphrase(index) }
            return true
        }
    }

    func dismissed() {
        clearPassphrases()
        guard !closed else { return }
        closed = true
        if let form { importer.dismiss(form: form) }
    }

    func close() {
        guard !closed, !busy else { return }
        if let form, !importer.close(form: form) { return }
        clearPassphrases()
        closed = true
        window.sheet = nil
    }
}

struct ImportSheet: View {
    let maxHeight: CGFloat
    let maxWidth: CGFloat
    @Environment(ImportStore.self) private var importer
    @Environment(WindowState.self) private var window
    @Environment(\.filePicker) private var picker

    var body: some View {
        ImportForm(model: ImportModel(importer: importer, window: window, picker: picker), maxHeight: maxHeight, maxWidth: maxWidth)
    }
}

private struct ImportForm: View {
    @State private var model: ImportModel
    let maxHeight: CGFloat
    let maxWidth: CGFloat
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @Environment(\.displayScale) private var displayScale
    @State private var headerHeight: CGFloat = 0
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @FocusState private var naming: Bool

    init(model: ImportModel, maxHeight: CGFloat, maxWidth: CGFloat) {
        _model = State(initialValue: model)
        self.maxHeight = maxHeight
        self.maxWidth = maxWidth
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = model.snapshot
        let done = snapshot.step == .done
        let preview = model.showsPreview && !done
        let width = min(CGFloat(theme.metrics.importWidth), maxWidth)
        let grid = ImportGrid(theme, width: width)
        VStack(spacing: 0) {
            VStack(spacing: 0) {
                SheetHeader(
                    title: L(done ? "ui-import-report" : "ui-import-title"), subtitle: L("ui-import-read-only"),
                    closeIdentifier: "import-close", canClose: !model.busy, close: model.close
                ) {}
                line
                if !done {
                    source
                    line
                }
                messages
                if preview {
                    summary
                    line
                    ImportColumns(model: model, grid: grid)
                    line
                }
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { headerHeight = $0 }
            if model.showsPreview {
                ScrollView {
                    Group {
                        if let report = snapshot.report, done {
                            ImportReport(report: report).padding(theme.spacing(4))
                        } else {
                            ImportRows(model: model, grid: grid)
                                .disabled(model.committing)
                        }
                    }
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                    .overlayScrollers()
                }
                .frame(height: max(min(contentHeight, maxHeight - headerHeight - footerHeight), 0))
            }
            VStack(spacing: 0) {
                line
                footer(done: done, preview: preview)
            }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
        }
        .frame(width: width)
        .floating()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-importer")
        .dropdownHost()
        .task { await model.begin() }
        .onDisappear { model.dismissed() }
    }

    private var line: some View {
        Rectangle().fill(settings.theme.color(.separator)).frame(height: CGFloat(settings.theme.metrics.separator) / displayScale)
    }

    private var source: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return HStack(spacing: theme.spacing(2)) {
            SegControl(labelID: "ui-import-source", choices: model.sourceChoices, selected: model.kind) { kind in Task { await model.read(kind) } }
            Text(verbatim: model.snapshot.path ?? "")
                .font(Font(theme.font(.small)).monospaced())
                .foregroundStyle(theme.color(.textSecondary))
                .lineLimit(1)
                .truncationMode(.middle)
                .textSelection(.enabled)
                .padding(.horizontal, theme.spacing(2))
                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h32), alignment: .leading)
                .background(theme.color(.background), in: shape)
                .overlay(shape.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
                .accessibilityIdentifier("import-path")
                .rokanTooltip(model.kind == .sshConfig ? L("ui-import-wildcards") : model.snapshot.path ?? "")
            ActionButton("ui-import-choose", icon: .folder, identifier: "import-choose", busy: model.reading, error: nil) {
                Task { await model.choose() }
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .padding(.horizontal, theme.spacing(4))
        .frame(height: CGFloat(theme.metrics.h56))
        .disabled(!model.canChoose)
    }

    @ViewBuilder private var messages: some View {
        let theme = settings.theme
        let emptyConfig = model.kind == .sshConfig && model.showsPreview && model.snapshot.step == .preview && model.snapshot.sections.isEmpty
        if model.error != nil || model.notice != nil || emptyConfig {
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                if let error = model.error {
                    ErrorText(text: error)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("import-error")
                }
                if emptyConfig {
                    Text(L("ui-import-wildcards")).foregroundStyle(theme.color(.textSecondary))
                }
                if let notice = model.notice {
                    Text(notice)
                        .foregroundStyle(theme.color(.statusWarn))
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("import-notice")
                }
            }
            .font(Font(theme.font(.body)))
            .padding(.horizontal, theme.spacing(4))
            .padding(.vertical, theme.spacing(2))
            .frame(maxWidth: .infinity, alignment: .leading)
            line
        }
    }

    private static let counts: [(name: String, color: ThemeColorName)] = [
        ("total", .text), ("ready", .textSecondary), ("existing", .textTertiary), ("unsupported", .textTertiary)
    ]

    private var summary: some View {
        let theme = settings.theme
        let counts = HStack(spacing: theme.spacing(3)) {
            ForEach(Array(zip(Self.counts, model.snapshot.summary.counts)), id: \.0.name) { count, text in
                Text(text)
                    .foregroundStyle(theme.color(count.color))
                    .accessibilityIdentifier("import-summary-\(count.name)")
            }
        }
        return ViewThatFits(in: .horizontal) {
            HStack {
                counts
                Spacer()
                options
            }
            VStack(alignment: .leading) {
                counts
                options
            }
        }
        .font(Font(theme.font(.body)))
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(4))
        .padding(.vertical, theme.spacing(2))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.color(.panel))
        .disabled(model.committing)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("import-summary")
    }

    private func caption(_ id: String) -> some View {
        Text(L(id))
            .font(Font(settings.theme.font(.small)))
            .foregroundStyle(settings.theme.color(.textTertiary))
            .accessibilityHidden(true)
    }

    private var options: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return HStack(spacing: theme.spacing(2)) {
            caption("ui-import-target")
            Dropdown(
                titleID: "ui-import-target", identifier: "import-target", choices: model.targetChoices, selected: model.targetSelection
            ) { model.chooseTarget($0) }
            if model.targetSelection == "new" {
                TextField(L("ui-import-target-name"), text: $model.newGroupName, prompt: Text(L("ui-import-target-name")))
                    .textFieldStyle(.plain)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .focused($naming)
                    .task { naming = true }
                    .padding(.horizontal, theme.spacing(2))
                    .frame(width: CGFloat(theme.metrics.sheetWidth) / 4, height: CGFloat(theme.metrics.h32))
                    .background(theme.color(.background), in: shape)
                    .overlay(shape.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
                    .accessibilityIdentifier("import-target-name")
            }
            if let duplicates = model.duplicates {
                caption("ui-import-duplicates")
                    .padding(.leading, theme.spacing(2))
                Dropdown(
                    titleID: "ui-import-duplicates", identifier: "import-duplicates", choices: model.duplicateChoices,
                    selected: duplicates
                ) { model.importer.overwriteDuplicates(on: $0 == "overwrite") }
            }
        }
    }

    private func footer(done: Bool, preview: Bool) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            if preview {
                Text(model.snapshot.summary.selection)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .accessibilityIdentifier("import-selected")
                Text(L("ui-import-encrypted"))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            if done {
                Button(L("ui-done")) { model.close() }
                    .keyboardShortcut(.defaultAction)
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .disabled(model.busy)
                    .accessibilityIdentifier("import-done")
            } else {
                Button(L("ui-cancel")) { model.close() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(model.busy)
                    .rokanTooltip("\(L("ui-cancel"))  ⎋")
                    .accessibilityIdentifier("import-cancel")
                if model.showsPreview {
                    ActionButton("ui-import-commit", icon: nil, identifier: "import-commit", busy: model.committing, error: nil) {
                        Task { await model.commit(using: confirmer) }
                    }
                    .disabled(!model.canCommit)
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                }
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .padding(.leading, theme.spacing(4))
        .padding(.trailing, theme.spacing(3))
        .frame(minHeight: CGFloat(theme.metrics.editorFooterHeight))
    }
}
