// Key management and known-host settings. Reload on entry because other pages can change deployment targets.
// Records come from stored state, not an event log. Bind even deferred picks to both connection ID and the exact
// displayed target. Reject stale pairs and pass the chosen endpoint to Rust for a second check.
//
// Capture the passphrase with the name and path before the bounded, off-actor key read. Discard invalidates the
// presentation and clears secret buffers. Check the presentation before handing file contents to Rust and before
// applying action results. A lock dismisses the sheet.
import Foundation
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class KeysModel {
    enum Sheet: String, Identifiable {
        case generate, importKey = "import", rename

        var id: String { rawValue }

        var action: Action {
            switch self {
            case .generate: .generate
            case .importKey: .importKey
            case .rename: .rename
            }
        }
    }

    enum Action: Hashable {
        case generate, importKey, rename, delete, deploy
        case deployment(String), revoke(String), removeHost(String)
    }

    struct Failure: Equatable {
        let action: Action
        let message: String
    }

    nonisolated static let keyFileLimit = 1 << 20

    let keys: KeysStore
    let passphrase = SecretBuffer()
    let keyText = SecretBuffer()
    let submittedPassphrase = SecretBuffer()
    @ObservationIgnored private var presentations = 0
    var name = ""
    private(set) var file: String?
    private(set) var sheet: Sheet?
    private(set) var target: DeployTargetView?
    private(set) var pending: Action?
    private(set) var failure: Failure?
    let copied = CopyMark()
    @ObservationIgnored private let picker: any FilePicker
    @ObservationIgnored private let pasteboard: any RokanKit.Pasteboard
    @ObservationIgnored private let confirmer: any Confirmer
    @ObservationIgnored private let app: AppModel

    init(
        keys: KeysStore, app: AppModel, picker: any FilePicker, pasteboard: any RokanKit.Pasteboard, confirmer: any Confirmer
    ) {
        self.keys = keys
        self.app = app
        self.picker = picker
        self.pasteboard = pasteboard
        self.confirmer = confirmer
    }

    static func identifier(_ row: KeyRow) -> String { "key-\(row.id)" }
    static func identifier(_ row: DeploymentView) -> String { "key-deployment-\(row.id)" }
    static func identifier(_ row: KnownHostRow) -> String { "known-host-\(row.authority)-\(row.fingerprint)" }
    static func usedBy(_ names: [String]) -> String { names.isEmpty ? L("ui-key-unused") : names.joined(separator: ", ") }

    var snapshot: KeysSnapshot { keys.snapshot }
    var busy: Bool { pending != nil || snapshot.busy }
    private var flow: RevokeFlow { RevokeFlow(keys: keys, app: app, confirmer: confirmer) }

    func error(_ action: Action) -> String? {
        failure?.action == action ? failure?.message : nil
    }

    func enter() async {
        await keys.reload()
    }

    func select(_ id: String) {
        keys.select(id: id)
    }

    func records(of key: String) -> [KeyRecord] {
        snapshot.records.filter { $0.key == key }
    }

    func copy(_ row: KeyRow) {
        select(row.id)
        copy()
    }

    func copyFingerprint(_ row: KnownHostRow) {
        pasteboard.copy(row.fingerprint)
    }

    func removeKnownHost(_ row: KnownHostRow) async {
        let confirmation = Confirmation(
            title: L("ui-known-host-remove-confirm", ["host": row.authority]),
            message: "\(row.fingerprint)\n\n\(L("ui-known-host-remove-note"))", action: L("ui-known-host-remove"),
            cancel: L("ui-cancel"), identifier: "known-host-remove"
        )
        guard await confirmer.confirm(confirmation) else { return }
        await perform(.removeHost(Self.identifier(row))) { await keys.removeKnownHost(row).message }
    }

    func copy() {
        guard let selected = snapshot.selected else { return }
        pasteboard.copy(selected.publicKey)
    }

    static func value(_ target: DeployTargetView) -> String {
        "\(target.connection) \(target.target)"
    }

    var targetChoices: [Choice<String>] {
        snapshot.targets.map {
            Choice(value: Self.value($0), title: "\($0.name) · \($0.target)", identifier: "key-deploy-target-\($0.connection)")
        }
    }

    var chosenTarget: DeployTargetView? {
        guard let target else { return nil }
        return snapshot.targets.contains { $0.connection == target.connection && $0.target == target.target } ? target : nil
    }

    var canDeploy: Bool { snapshot.selected != nil && chosenTarget != nil && !busy }

    func pickTarget(_ value: String) {
        target = snapshot.targets.first { Self.value($0) == value }
    }

    func deploy() async {
        guard canDeploy, let key = snapshot.selected?.id, let chosen = chosenTarget else { return }
        await perform(.deploy) { await keys.deploy(key: key, connection: chosen.connection, target: chosen.target).message }
    }

    func deploymentAction(_ row: DeploymentView, _ action: DeploymentAction) async {
        await perform(.deployment(row.id)) { await keys.deploymentAction(deployment: row.id, action: action).message }
    }

    func delete() async {
        guard let selected = snapshot.selected else { return }
        let confirmation = Confirmation(
            title: L("ui-key-delete-confirm"), message: selected.name, action: L("ui-delete"), cancel: L("ui-cancel"),
            identifier: "key-delete"
        )
        let generation = app.lockGeneration
        guard await confirmer.confirm(confirmation) else { return }
        app.syncLock()
        guard generation == app.lockGeneration else { return }
        await perform(.delete) { await flow.delete(.key(id: selected.id)).failure }
    }

    func revoke(_ row: DeploymentView) async {
        await perform(.revoke(row.id)) {
            await flow.revoke(connection: row.connection, deployment: row.id, label: "\(row.name) · \(row.target)").failure
        }
    }

    func open(_ sheet: Sheet) {
        presentations += 1
        name = sheet == .rename ? snapshot.selected?.name ?? "" : ""
        file = nil
        passphrase.clear()
        failure = nil
        self.sheet = sheet
        withObservationTracking { _ = app.lockGeneration } onChange: { [weak self] in
            Task { @MainActor in self?.cancel() }
        }
    }

    func cancel() {
        discard()
        file = nil
        sheet = nil
    }

    func chooseFile() async {
        if let path = await picker.pick(directory: false, types: []) { file = path }
    }

    var canConfirm: Bool { sheet != nil && pending == nil && (sheet != .importKey || file != nil) }

    func confirm() async {
        guard canConfirm, let sheet else { return }
        let (name, presentation) = (name, presentations)
        let done: Bool
        switch sheet {
        case .generate:
            done = await perform(.generate, in: presentation) { await keys.generate(name: name).message }
        case .importKey:
            guard let file else { return }
            submittedPassphrase.value = passphrase.value
            passphrase.clear()
            done = await perform(.importKey, in: presentation) { await importFile(file, name: name, presentation: presentation) }
        case .rename:
            guard let id = snapshot.selected?.id else { return }
            done = await perform(.rename, in: presentation) { await keys.rename(id: id, name: name).message }
        }
        if done { cancel() }
    }

    func discard() {
        presentations += 1
        passphrase.clear()
        submittedPassphrase.clear()
        keyText.clear()
    }

    private func importFile(_ path: String, name: String, presentation: Int) async -> String? {
        do {
            let text = try await Task.detached { try Self.read(path) }.value
            guard presentation == presentations else { return nil }
            keyText.value = text
        } catch {
            submittedPassphrase.clear()
            return (error as? TooLarge).map { _ in L("ui-key-file-too-large") } ?? error.localizedDescription
        }
        return await keys.import(name: name, text: keyText.take() ?? "", passphrase: submittedPassphrase.take()).message
    }

    private struct TooLarge: Error {}

    nonisolated private static func read(_ path: String) throws -> String {
        let handle = try FileHandle(forReadingFrom: URL(fileURLWithPath: path))
        defer { try? handle.close() }
        let data = try handle.read(upToCount: keyFileLimit + 1) ?? Data()
        guard data.count <= keyFileLimit else { throw TooLarge() }
        return String(decoding: data, as: UTF8.self)
    }

    @discardableResult private func perform(
        _ action: Action, in presentation: Int? = nil, _ body: () async -> String?
    ) async -> Bool {
        pending = action
        failure = nil
        let message = await body()
        pending = nil
        guard presentation == nil || presentation == presentations else { return false }
        failure = message.map { Failure(action: action, message: $0) }
        return message == nil
    }
}

struct KeysSection: View {
    @Environment(KeysStore.self) private var keys
    @Environment(AppModel.self) private var app
    @Environment(\.filePicker) private var picker
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.confirmer) private var confirmer
    @Environment(\.fileSaver) private var saver

    var body: some View {
        KeysContent(
            model: KeysModel(
                keys: keys, app: app, picker: picker, pasteboard: pasteboard, confirmer: confirmer
            ),
            security: SecurityModel(app: app, saver: saver)
        )
    }
}

enum KeysTab: Hashable {
    case keys, knownHosts
}

private struct KeysContent: View {
    @State private var model: KeysModel
    @State private var security: SecurityModel
    @State private var filter = ""
    @State private var showRootChange = false
    @State private var exportAfterChange = false
    @State private var width: CGFloat = 0
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale

    init(model: KeysModel, security: SecurityModel) {
        _model = State(initialValue: model)
        _security = State(initialValue: security)
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = model.snapshot
        VStack(alignment: .leading, spacing: 0) {
            header(snapshot)
            separator(horizontal: true)
            switch window.keysTab {
            case .keys:
                let detailWidth = CGFloat(theme.metrics.detailWidth)
                let beside = width - detailWidth - theme.spacing(6) * 2 >= KeyTable.minWidth(theme)
                HStack(spacing: 0) {
                    ScrollView {
                        VStack(alignment: .leading, spacing: theme.spacing(4)) {
                            if let error = snapshot.refreshError {
                                ErrorText(text: error, role: .small)
                                    .accessibilityIdentifier("keys-error")
                            }
                            KeyCards(security: security) {
                                security.recovery.open(changeRoot: model.keys)
                                showRootChange = true
                            }
                            KeyTable(model: model)
                            if !beside, let selected = snapshot.selected {
                                KeyDetailView(model: model, key: selected)
                                    .padding(theme.spacing(4))
                                    .background(theme.color(.panel), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                            }
                        }
                        .padding(theme.spacing(6))
                        .overlayScrollers()
                    }
                    if beside, let selected = snapshot.selected {
                        separator(horizontal: false)
                        ScrollView {
                            KeyDetailView(model: model, key: selected)
                                .padding(theme.spacing(4))
                                .overlayScrollers()
                        }
                        .frame(width: detailWidth)
                        .background(theme.color(.panel))
                    }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            case .knownHosts:
                ScrollView {
                    KnownHostsList(model: model, query: filter)
                        .padding(theme.spacing(6))
                        .overlayScrollers()
                }
            }
        }
        .task { await model.enter() }
        .sheet(item: Binding(get: { model.sheet }, set: { if $0 == nil { model.cancel() } })) { sheet in
            KeySheet(model: model, sheet: sheet)
        }
        .background { securitySheets }
        .onChange(of: app.lockGeneration) {
            exportAfterChange = false
            showRootChange = false
            security.cancel()
        }
    }

    private func header(_ snapshot: KeysSnapshot) -> some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(3)) {
            Text(L("ui-keys-title"))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .accessibilityAddTraits(.isHeader)
            NavTabs(
                panel: true,
                choices: [
                    Choice(value: KeysTab.keys, title: L("ui-keys-tab"), identifier: "keys-tab-keys", detail: String(snapshot.keys.count)),
                    Choice(value: KeysTab.knownHosts, title: L("ui-known-hosts"), identifier: "keys-tab-known-hosts",
                           detail: String(snapshot.knownHosts.count), help: L("ui-tip-known-hosts")),
                ],
                selected: window.keysTab
            ) { window.keysTab = $0 }
            .fixedSize()
            Spacer(minLength: 0)
            if window.keysTab == .keys {
                Group {
                    Button { model.open(.importKey) } label: { Label(L("ui-key-import") + "…", icon: .downloadSimple) }
                        .accessibilityIdentifier("key-import")
                    Button { model.open(.generate) } label: { Label(L("ui-key-generate") + "…", icon: .plus) }
                        .accessibilityIdentifier("key-generate")
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            } else {
                CommandField(text: filter, placeholder: L("ui-sidebar-filter"), identifier: "known-hosts-filter", icon: .magnifyingGlass) {
                    filter = $0
                }
                .frame(maxWidth: CGFloat(theme.metrics.detailWidth))
            }
        }
        .padding(.horizontal, theme.spacing(6))
        .frame(height: CGFloat(theme.metrics.h44))
    }

    private func separator(horizontal: Bool) -> some View {
        let line = CGFloat(settings.theme.metrics.separator) / displayScale
        return Rectangle()
            .fill(settings.theme.color(.separator))
            .frame(width: horizontal ? nil : line, height: horizontal ? line : nil)
    }

    private var securitySheets: some View {
        Color.clear
            .sheet(isPresented: $showRootChange, onDismiss: {
                security.recovery.close()
                if exportAfterChange {
                    exportAfterChange = false
                    if !app.lockedNow { security.open(.export) }
                }
            }) {
                RootChangeSheet(security: security, close: { showRootChange = false }, export: {
                    exportAfterChange = true
                    showRootChange = false
                })
            }
            .background {
                Color.clear.sheet(item: Binding(get: { security.sheet }, set: { if $0 == nil { security.cancel() } })) {
                    SecuritySheet(model: security, sheet: $0)
                }
            }
    }
}

private struct KeySheet: View {
    let model: KeysModel
    let sheet: KeysModel.Sheet
    @Environment(SettingsStore.self) private var settings

    private var titleID: String {
        switch sheet {
        case .generate: "ui-key-generate"
        case .importKey: "ui-key-import"
        case .rename: "ui-key-rename"
        }
    }

    var body: some View {
        @Bindable var model = model
        @Bindable var passphrase = model.passphrase
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            Text(L(titleID))
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .accessibilityAddTraits(.isHeader)
            TextInput("ui-key-name", text: $model.name, identifier: "key-name", focusOnAppear: true)
            if sheet == .importKey {
                HStack(spacing: theme.spacing(2)) {
                    Button(L("ui-key-file")) { Task { await model.chooseFile() } }
                        .accessibilityIdentifier("key-file")
                    Text(model.file ?? "")
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .accessibilityIdentifier("key-file-path")
                }
                TextInput("ui-key-passphrase", text: $passphrase.value, identifier: "key-passphrase", secure: true)
            }
            HStack(spacing: theme.spacing(2)) {
                Spacer()
                Button(L("ui-cancel")) { model.cancel() }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("key-sheet-cancel")
                    .disabled(model.pending != nil)
                ActionButton(
                    sheet == .rename ? "ui-key-rename" : "ui-create", icon: nil, identifier: "key-sheet-confirm",
                    busy: model.pending == sheet.action, error: model.error(sheet.action)
                ) {
                    Task { await model.confirm() }
                }
                .keyboardShortcut(.defaultAction)
                .disabled(!model.canConfirm)
                .buttonStyle(RokanButtonStyle(kind: .primary))
            }
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
        .floating()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-key-\(sheet.rawValue)")
        .dropdownHost()
        .onDisappear {
            model.discard()
        }
    }
}
