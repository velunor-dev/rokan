// The window owns revealed values, drafts, one-time keys and argument text. Recheck
// the live ticket after every platform callback, even before Bridge delivers a lock.
// History pages index the matching metadata version and only resend changed records.
// The catalog stays equal when a key expires, so views watch the validity texts, which are made again with every catalog
// version, language and clock change.
// approving asks again whenever the core answers that the write is still unapproved: the keys that reach the group can
// change while the question is up.
import Combine
import Foundation
import Observation
import RokanCore

public extension AiSection {
    static var allCases: [Self] { [.keys, .secrets, .calls, .clients] }
}

@MainActor @Observable public final class AiStore {
    public typealias Section = AiSection
    private let app: RokanCore.App
    private let model: AiModel
    private var snapshot: AiSnapshot
    private var catalog: AiCatalog
    @ObservationIgnored private var clock: AnyCancellable?
    private var revealed: [String: SecretBuffer] = [:]
    public private(set) var secretDraft: AiSecretDraft?
    public private(set) var created: CreatedKey?
    public private(set) var arguments: String?
    public private(set) var servers: ServersSnapshot
    public private(set) var history: [CallRow] = []
    public private(set) var calls: [CallRow] = []
    public private(set) var callsToday: UInt32 = 0
    public private(set) var validity: [String: KeyValidity] = [:]

    public var section: Section {
        get { snapshot.section }
        set { model.selectSection(section: newValue); sync() }
    }
    public var selection: String? {
        get { snapshot.selection }
        set { model.selectKey(id: newValue); sync() }
    }
    public var secretSelection: String? {
        get { snapshot.secretSelection }
        set { model.selectSecret(id: newValue); sync() }
    }
    public var filter: CallFilter {
        get { snapshot.filter }
        set { model.setFilter(filter: newValue); sync() }
    }
    public var error: String? {
        get { snapshot.error }
        set { model.setError(message: newValue); sync() }
    }
    public var keys: [AccessKeyRow] { catalog.keys }
    public var secrets: [PlatformSecretRow] { catalog.secrets }
    public var pauses: [PauseRow] { catalog.pauses }
    public var pausedKeyCount: UInt32 { snapshot.pausedKeyCount }
    public var selected: AccessKeyRow? { snapshot.selected }
    public var selectedSecret: PlatformSecretRow? { snapshot.selectedSecret }
    public var importedPath: String? { snapshot.importedPath }
    public var sheet: AiSheet? { snapshot.sheet }
    public var editing: AccessKeyRow? { snapshot.editing }
    public var installing: Bool { snapshot.installing }
    public var saving: Bool { snapshot.saving }
    public var cli: InstallResult? { snapshot.cli }
    public var skill: String? { snapshot.skill }

    init(app: RokanCore.App, bridge: Bridge) {
        self.app = app
        model = app.ai()
        snapshot = model.state()
        catalog = model.catalog()
        servers = model.servers()
        updateValidity()
        if snapshot.historyVersion != 0 { sync(initial: true) }
        bridge.on(.ai) { [weak self] in self?.sync() }
        bridge.on(.settings) { [weak self] in
            self?.refreshServers()
            self?.updateValidity()
        }
        let names: [Notification.Name] = [.NSCalendarDayChanged, .NSSystemTimeZoneDidChange, .NSSystemClockDidChange]
        clock = Publishers.MergeMany(names.map { NotificationCenter.default.publisher(for: $0) })
            .receive(on: DispatchQueue.main).sink { [weak self] _ in
                self?.updateToday()
                self?.updateValidity()
            }
    }

    public func setVisible(_ visible: Bool) { model.setVisible(visible: visible) }

    private func updateToday() { callsToday = model.callsToday() }

    private func updateValidity() {
        validity = Dictionary(uniqueKeysWithValues: keys.map { ($0.id, keyValidity(key: $0)) })
    }

    func loadCalls(_ next: AiSnapshot, previous: AiSnapshot?) -> Bool {
        let table = next.recordTable
        let size = Int(table.blockSize)
        var records = history
        var indices: [UInt32] = []
        indices.reserveCapacity(Int(next.count))
        for (block, stamp) in table.blocks.enumerated() {
            let offset = block * size
            let changed = previous.map { !$0.recordTable.blocks.indices.contains(block) || $0.recordTable.blocks[block] != stamp } ?? true
            if !changed && offset >= next.count { continue }
            let page = model.callRows(offset: UInt32(offset), limit: table.blockSize, recordsVersion: changed ? 0 : next.recordsVersion)
            guard page.version == next.historyVersion, page.recordsVersion == next.recordsVersion else { return false }
            if let rows = page.records {
                records.replaceSubrange(offset..<min(offset + size, records.count), with: rows)
            }
            indices.append(contentsOf: page.indices)
        }
        if previous?.recordsVersion != next.recordsVersion {
            records.removeLast(records.count - Int(table.count))
            history = records
            updateToday()
        }
        calls = indices.map { records[Int($0)] }
        return true
    }

    private func refreshServers() {
        let current = model.servers()
        if current != servers { servers = current }
    }

    private func sync(initial: Bool = false) {
        let next = model.state()
        guard initial || next != snapshot else { return }
        if initial || next.historyVersion != snapshot.historyVersion {
            guard loadCalls(next, previous: initial ? nil : snapshot) else {
                Task { [weak self] in self?.sync(initial: initial) }
                return
            }
        }
        if next.presentation != snapshot.presentation { clearSheet() }
        if next.detail != snapshot.detail { clearRevealed() }
        if next.catalogVersion != snapshot.catalogVersion {
            catalog = model.catalog()
            updateValidity()
        }
        snapshot = next
    }

    private func clearSheet() {
        secretDraft?.clear()
        secretDraft = nil
        created = nil
        arguments = nil
    }

    private func clearRevealed() {
        for buffer in revealed.values { buffer.clear() }
        revealed.removeAll()
    }

    func lock() {
        clearSheet()
        clearRevealed()
        sync()
    }

    public func callParties() -> CallParties { model.callParties() }

    public func refreshHistory() async {
        await perform(model.refreshHistory())
        updateToday()
    }

    public func reload(keysOnly: Bool = false) async {
        await perform(model.reload(keysOnly: keysOnly))
        refreshServers()
        updateToday()
    }

    public func enableKey(_ key: AccessKeyRow? = nil) async { await perform(model.enableKey(id: key?.id)) }

    @discardableResult public func configureMcp(_ enabled: Bool, port: UInt16) async -> String? {
        defer { refreshServers() }
        return await perform(model.configureMcp(enabled: enabled, port: port))
    }

    public func configureMcpPort(_ port: UInt16) async {
        await perform(model.configureMcpPort(port: port))
        refreshServers()
    }

    public func configureCli(_ enabled: Bool) async {
        await perform(model.configureCli(enabled: enabled))
        refreshServers()
    }

    public func edit(_ key: AccessKeyRow? = nil) { model.editKey(key: key); sync() }
    public func dismiss() { model.dismiss(); sync() }

    public var presentation: UInt64 { snapshot.presentation }
    public var detail: UInt64 { snapshot.detail }

    private func submit(_ request: AiRequest?) -> Task<Void, Never>? {
        guard let request else { return nil }
        sync()
        return Task { _ = await perform(request) }
    }

    @discardableResult public func saveKey(ticket: UInt64, id: String?, name: String, tier: Tier, desktop: DesktopTier = .none, scope: AccessScope,
                                             expiresAt: Int64?, secretIds: [String] = []) -> Task<Void, Never>? {
        let draft = KeyDraftInput(name: name, tier: tier, desktop: desktop, scope: scope,
                                  expiresAt: expiresAt, secretIds: secretIds)
        return submit(model.saveKey(ticket: ticket, id: id, draft: draft))
    }

    public func concealSecrets() { model.concealSecrets(); sync() }

    public func visibleValue(_ name: String) -> String? {
        guard let buffer = revealed[name], let id = secretSelection,
              model.permitsVariable(id: id, name: name, ticket: snapshot.detail) else { return nil }
        return buffer.value
    }

    private func readSecret(_ name: String, id: String, detail: UInt64, use: @escaping @MainActor (String) -> Void) -> Task<Void, Never>? {
        guard let request = model.readVariable(id: id, name: name, ticket: detail) else { return nil }
        return Task {
            guard case .variable(let ticket, let value) = try? await request.wait(), !Task.isCancelled,
                  model.permitsVariable(id: id, name: name, ticket: ticket) else { return }
            use(value)
        }
    }

    @discardableResult public func toggleSecret(_ name: String, id: String, detail: UInt64) -> Task<Void, Never>? {
        guard snapshot.detail == detail, secretSelection == id else { return nil }
        if let buffer = revealed.removeValue(forKey: name) { buffer.clear(); return nil }
        return readSecret(name, id: id, detail: detail) { value in
            let buffer = SecretBuffer()
            buffer.value = value
            self.revealed[name] = buffer
        }
    }

    @discardableResult public func copySecret(_ name: String, id: String, detail: UInt64, to board: any Pasteboard) -> Task<Void, Never>? {
        readSecret(name, id: id, detail: detail) { board.copy($0) }
    }

    public func editSecret(_ row: PlatformSecretRow? = nil) async { await perform(model.editSecret(row: row)) }

    public func importSecret(using picker: any FilePicker) async {
        let ticket = model.beginEditor()
        sync()
        guard let path = await picker.pick(directory: false, types: [], showHidden: true) else { return }
        await perform(model.previewSecret(ticket: ticket, path: path))
    }

    public func previewSecret(path: String) async {
        await perform(model.previewSecret(ticket: model.beginEditor(), path: path))
    }

    public func acceptImport() { model.acceptImport(); sync() }

    @discardableResult public func saveSecret(_ draft: AiSecretDraft) -> Task<Void, Never>? {
        guard draft === secretDraft, draft.valid else { return nil }
        let input = SecretDraftInput(name: draft.name, platform: draft.platform, note: draft.note,
                                     vars: draft.fields.map { SecretVar(name: $0.name, value: $0.value.value) })
        return submit(model.saveSecret(ticket: snapshot.presentation, id: draft.id, draft: input))
    }

    public func deleteSecret(_ row: PlatformSecretRow, using prompt: any Confirmer) async {
        await perform(model.question(action: .deleteSecret(id: row.id)), using: prompt)
    }

    public func dismissImportNotice() { model.dismissImportNotice(); sync() }

    public func trashImport(move: (URL) throws -> Void = {
        try FileManager.default.trashItem(at: $0, resultingItemURL: nil)
    }) async {
        guard let request = model.trashImport() else { return }
        sync()
        defer { sync() }
        guard case .trash(let source, let path) = try? await request.wait(), model.currentImport(source: source) else { return }
        do {
            if let path { try move(URL(fileURLWithPath: path)) }
            model.dismissImportNotice()
        } catch {
            self.error = error.message
        }
    }

    public func copyConfig(to board: any Pasteboard) {
        if let config = created?.mcpConfig, !app.state().lock.locked, model.presented(ticket: snapshot.presentation) { board.copy(config) }
    }

    public func copyEnvironment(to board: any Pasteboard) {
        if let created, !app.state().lock.locked, model.presented(ticket: snapshot.presentation) { board.copy(created.envLine) }
    }

    public func revoke(_ key: AccessKeyRow, using prompt: any Confirmer) async {
        await perform(model.question(action: .revoke(id: key.id)), using: prompt)
    }

    public func resume(_ pause: PauseRow, host: String, using prompt: any Confirmer) async {
        await perform(model.question(action: .resume(key: pause.keyId, connection: pause.connectionId, host: host)), using: prompt)
    }

    public func approving<T>(
        using prompt: any Confirmer, _ write: (MoveApproval?) async -> Result<T, StoreError>
    ) async -> Result<T?, StoreError> {
        var approval: MoveApproval?
        while true {
            let result = await write(approval)
            guard case .failure(let error) = result, case .unapproved(let group) = error.kind else { return result.map { $0 } }
            let ticket = snapshot.presentation
            do {
                guard case .approved(let agreed) = try await answer(model.question(action: .move(group: group)), using: prompt),
                      model.presented(ticket: ticket) else { return .success(nil) }
                approval = agreed
            } catch {
                return .failure(StoreError(error))
            }
        }
    }

    public func display(_ row: CallRow) async -> CallDisplay? {
        guard let epoch = model.displayEpoch() else { return nil }
        let language = Labels.shared.language
        func current() -> Bool {
            !Task.isCancelled && language == Labels.shared.language && model.displayEpoch() == epoch
        }
        do {
            let display = try await model.callDisplay(row: row)
            return current() ? display : nil
        } catch {
            if current() { self.error = error.message }
            return nil
        }
    }

    public func showArguments(_ row: CallRow) async { await perform(model.showArguments(id: row.id)) }
    public func clear(using prompt: any Confirmer) async { await perform(model.question(action: .clear), using: prompt) }
    public func installCli() async { await perform(model.install()) }

    public func installSkill(dir: String?, using prompt: any Confirmer) async {
        await perform(model.question(action: .installSkill(dir: dir)), using: prompt)
    }

    private func answer(_ request: AiRequest, using confirmer: (any Confirmer)?) async throws -> AiResult {
        let result = try await request.wait()
        guard case .ask(let prompt) = result, let confirmer, prompt.current() else { return result }
        let text = prompt.text()
        let choice = await confirmer.ask(Confirmation(
            title: text.title, message: text.message, action: text.action, cancel: L("ui-cancel"),
            identifier: prompt.identifier(), grants: prompt.grants()
        ))
        return try await prompt.answer(answer: choice).wait()
    }

    @discardableResult private func perform(_ request: AiRequest?, using prompt: (any Confirmer)? = nil) async -> String? {
        guard let request else { return nil }
        sync()
        do {
            let result = try await answer(request, using: prompt)
            sync()
            switch result {
            case .created(let ticket, let key) where model.presented(ticket: ticket): created = key
            case .arguments(let ticket, let text) where model.presented(ticket: ticket): arguments = text
            case .draft(let ticket, let row, let vars, let source) where model.presented(ticket: ticket):
                secretDraft = AiSecretDraft(row: row, vars: vars, source: source)
            default: break
            }
            return nil
        } catch {
            sync()
            return error.message
        }
    }
}

public extension Tier {
    @MainActor var permission: String { tierLabel(tier: self) }
}

public extension SecretPlatform {
    @MainActor var label: String { platformLabel(platform: self) }
}

@MainActor public enum SecretLabels {
    public static var title: String { L("ui-ai-secrets") }
    public static var new: String { L("ui-ai-secret-new") }
    public static var edit: String { L("ui-ai-secret-edit") }
    public static var empty: String { L("ui-ai-secret-empty") }
    public static var name: String { L("ui-ai-secret-name") }
    public static var platform: String { L("ui-ai-secret-platform") }
    public static var variables: String { L("ui-ai-secret-vars") }
    public static var keyCount: String { L("ui-ai-secret-keys") }
    public static var note: String { L("ui-ai-secret-note") }
    public static var variableName: String { L("ui-ai-secret-var-name") }
    public static var value: String { L("ui-ai-secret-value") }
    public static var addVariable: String { L("ui-ai-secret-add-var") }
    public static var show: String { L("ui-ai-secret-show") }
    public static var hide: String { L("ui-ai-secret-hide") }
    public static var copy: String { L("ui-ai-secret-copy") }
    public static var importFile: String { L("ui-ai-secret-import") }
    public static var preview: String { L("ui-ai-secret-preview") }
    public static var plainText: String { L("ui-ai-secret-plaintext") }
    public static var trash: String { L("ui-ai-secret-trash") }
    public static func deleteTitle(_ name: String) -> String { secretDeleteTitle(name: name) }
}

@MainActor @Observable public final class AiSecretDraft {
    @MainActor @Observable public final class Field: Identifiable {
        public let id = UUID()
        @ObservationIgnored weak var draft: AiSecretDraft?
        public var name: String { didSet { draft?.validate() } }
        public let value = SecretBuffer()

        init(_ variable: SecretVar? = nil) {
            name = variable?.name ?? ""
            value.value = variable?.value ?? ""
        }
    }

    public let id: String?
    public let source: EnvSource?
    public var name: String { didSet { validate() } }
    public private(set) var check: SecretCheck
    public var platform: SecretPlatform
    public var note: String
    public private(set) var fields: [Field]

    init(row: PlatformSecretRow?, vars: [SecretVar], source: EnvSource? = nil) {
        id = row?.id
        self.source = source
        name = row?.name ?? ""
        platform = row?.platform ?? .other
        note = row?.note ?? ""
        fields = vars.map { Field($0) }
        check = secretCheck(name: row?.name ?? "", variables: vars.map(\.name))
        for field in fields { field.draft = self }
    }

    private func validate() {
        check = secretCheck(name: name, variables: fields.map(\.name))
    }

    public var valid: Bool { check.valid }

    public func addField() {
        guard check.canAdd else { return }
        let field = Field()
        field.draft = self
        fields.append(field)
        validate()
    }

    public func removeField(_ field: Field) {
        field.value.clear()
        field.draft = nil
        fields.removeAll { $0 === field }
        validate()
    }

    func clear() {
        for field in fields { field.value.clear() }
    }
}
