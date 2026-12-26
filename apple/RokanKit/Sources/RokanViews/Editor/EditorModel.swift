// Per-presentation connection editor. Rust owns the form, but cannot see uncommitted drafts. Compare UTF-8 bytes
// even for canonically equivalent strings and invalidate connection tests on local edits. Flush before changing
// list positions so indexed drafts still reach their original rows.
//
// Parse the whole host draft with splitAddress before applying any of its parts. An embedded user or port overrides
// its separate draft. Never echo rejected input, which may contain a password. An invalid address blocks test and
// save but does not prevent flushing other fields.
//
// Leave untouched passwords alone. Discard unsent secrets when removing a method or proxy. Rust retains submitted
// secrets across failed saves. Confirm credential loss after flushing and recheck the destination group after
// awaiting AI access approval.
//
// Keep edits blocked through Save and Connect. Capture the save counter at the host-key removal click, before
// queuing work, and recheck it after confirmation. A later save invalidates the click even if already finished.
//
// Only explicit mode changes update the preference. Rust decides when a form initially needs advanced mode.
// Keep error anchors consistent with EditorSheet so it can reveal failures after switching modes.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class EditorModel {
    enum Field: Hashable {
        case text(EditorField)
        case proxyHost, proxyPort, proxyUser
        case agentPath(Int)
    }

    enum Pending {
        case save, connect
    }

    enum Action: Hashable {
        case deployment(String)
        case hostKey(String)
    }

    struct Reveal: Equatable {
        let field: EditorField
        let serial: Int
    }

    let editor: EditorStore
    let password = SecretBuffer()
    let proxyPassword = SecretBuffer()
    private(set) var drafts: [Field: String] = [:]
    private(set) var tagText = ""
    private(set) var pending: Pending?
    private(set) var deploying: String?
    private(set) var removing: String?
    private(set) var actionError: String?
    private(set) var failures: [Action: String] = [:]
    private(set) var advanced: Bool
    let modeStatus = PickStatus()
    var section = EditorSection.basic
    private(set) var navigated = false
    private(set) var revealed: Reveal?
    private(set) var addressError: AddressIssue?
    private var picked: (kind: AuthKind, over: [AuthChoice])?
    @ObservationIgnored private var kept: [AuthKind: [AuthChoice]] = [:]
    @ObservationIgnored private let hosts: HostsStore
    @ObservationIgnored private let window: WindowState
    @ObservationIgnored private let app: AppModel
    @ObservationIgnored private let confirmer: any Confirmer
    @ObservationIgnored private let flow: RevokeFlow
    @ObservationIgnored private var finished = false
    @ObservationIgnored private(set) var saves = 0

    init(
        editor: EditorStore, hosts: HostsStore, keys: KeysStore, window: WindowState, app: AppModel, confirmer: any Confirmer
    ) {
        self.editor = editor
        self.hosts = hosts
        self.window = window
        self.app = app
        self.confirmer = confirmer
        flow = RevokeFlow(keys: keys, app: app, confirmer: confirmer)
        advanced = app.settings.snapshot.editorAdvanced || editorNeedsAdvanced(snapshot: editor.snapshot)
    }

    @discardableResult func setAdvanced(_ on: Bool) -> Task<Void, Never> {
        advanced = on
        let settings = app.settings
        return modeStatus.run { try await settings.setEditorAdvanced(on).get() }
    }

    func select(_ section: EditorSection) {
        self.section = section
        navigated = true
    }

    func openAdvanced(_ section: EditorSection) {
        self.section = section
        advanced = true
    }

    private func reveal(_ fields: [EditorField]) {
        guard let target = editorReveal(fields: fields) else { return }
        section = target.section
        revealed = Reveal(field: target.field, serial: (revealed?.serial ?? 0) + 1)
        if target.advanced { advanced = true }
    }

    static func anchor(_ field: EditorField) -> String { "editor-\(field)-error" }

    var namePlaceholder: String {
        guard case .parsed(_, let host, _) = splitAddress(text: text(.text(.host))) else { return "" }
        return host
    }

    static func outcomeColor(_ outcome: DeploymentOutcome) -> ThemeColorName {
        switch outcome {
        case .pending: .textSecondary
        case .done: .statusOk
        case .warning: .statusWarn
        case .failed: .statusAlert
        }
    }

    static func actionLabel(_ action: DeploymentAction) -> String {
        switch action {
        case .resume: "ui-deploy-resume"
        case .verify: "ui-deploy-verify"
        case .redeploy: "ui-deploy-redeploy"
        }
    }

    static func revokeLabel(_ action: RevokeAction) -> String {
        switch action {
        case .revoke: "ui-deploy-revoke"
        case .resume: "ui-deploy-revoke-resume"
        }
    }

    var busy: Bool { pending != nil || editor.snapshot.saving }

    var testing: Bool { editor.snapshot.test == .running }

    var testResult: (passed: Bool, summary: String, text: String)? {
        switch editor.snapshot.test {
        case .passed(let summary, let text): (true, summary, text)
        case .failed(let text): (false, text, text)
        case .idle, .running: nil
        }
    }

    func test() {
        guard !busy, removing == nil else { return }
        guard flush() else { return reveal([.host]) }
        reveal(editor.test())
    }

    func rejected() {
        if let field = editor.snapshot.testRejection?.field { reveal([field]) }
    }

    private func changed(flushDrafts: Bool = false) {
        actionError = nil
        if flushDrafts {
            flush()
        } else if editor.snapshot.test != .idle {
            editor.cancelTest()
        }
    }

    private func same(_ a: String, _ b: String) -> Bool { a.utf8.elementsEqual(b.utf8) }

    var dirty: Bool {
        !drafts.isEmpty || !tagText.isEmpty || !password.value.isEmpty || !proxyPassword.value.isEmpty || editor.snapshot.dirty
    }

    var formError: String? {
        editor.snapshot.errors.first { $0.field == .form }?.message ?? actionError
    }

    func fieldError(_ field: EditorField) -> String? {
        if field == .host, let addressError {
            switch addressError {
            case .password: return L("ui-editor-address-password")
            case .user: return L("ui-editor-address-user")
            case .host: return L("ui-editor-address-host")
            case .port: return L("ui-editor-address-port")
            }
        }
        return editor.snapshot.errors.first { $0.field == field }?.message
    }

    func error(_ action: Action) -> String? {
        failures[action]
    }

    func text(_ field: Field) -> String {
        drafts[field] ?? stored(field)
    }

    func edit(_ field: Field, _ value: String) {
        guard !busy else { return }
        if !same(value, text(field)) { changed() }
        if field == .text(.host) { addressError = nil }
        drafts[field] = same(value, stored(field)) ? nil : value
    }

    func commit(_ field: Field) {
        guard !busy else { return }
        write(field)
    }

    private func stored(_ field: Field) -> String {
        let snapshot = editor.snapshot
        switch field {
        case .text(.name): return snapshot.name
        case .text(.host): return snapshot.host
        case .text(.port): return snapshot.port
        case .text(.user): return snapshot.user
        case .text(.notes): return snapshot.notes
        case .text(.startup): return snapshot.startup
        case .text: return ""
        case .proxyHost: return snapshot.proxy?.host ?? ""
        case .proxyPort: return snapshot.proxy?.port ?? ""
        case .proxyUser: return snapshot.proxy?.user ?? ""
        case .agentPath(let index):
            guard snapshot.auth.indices.contains(index), case .agentPath(let path) = snapshot.auth[index] else { return "" }
            return path
        }
    }

    @discardableResult private func write(_ field: Field) -> Bool {
        guard let value = drafts.removeValue(forKey: field) else { return true }
        let snapshot = editor.snapshot
        switch field {
        case .text(.host):
            switch splitAddress(text: value) {
            case .invalid(let error):
                drafts[field] = value
                addressError = error
                return false
            case .parsed(let user, let host, let port):
                addressError = nil
                for (part, value) in [(EditorField.user, user), (.port, port)] {
                    guard let value else { continue }
                    drafts[.text(part)] = nil
                    editor.setText(field: part, value: value)
                }
                editor.setText(field: .host, value: host)
            }
        case .text(let field): editor.setText(field: field, value: value)
        case .proxyHost, .proxyPort, .proxyUser:
            guard var proxy = snapshot.proxy else { return true }
            switch field {
            case .proxyHost: proxy.host = value
            case .proxyPort: proxy.port = value
            default: proxy.user = value
            }
            editor.setProxy(proxy: proxy)
        case .agentPath(let index):
            guard snapshot.auth.indices.contains(index) else { return true }
            var auth = snapshot.auth
            auth[index] = .agentPath(path: value)
            editor.setAuth(auth: auth)
        }
        return true
    }

    @discardableResult private func flush() -> Bool {
        let address = write(.text(.host))
        for field in Array(drafts.keys) where field != .text(.host) { write(field) }
        let tag = tagText
        tagText = ""
        addTags([tag])
        sendPasswords()
        return address
    }

    private func sendPasswords() {
        if let secret = password.take() { editor.setPassword(password: secret) }
        if let secret = proxyPassword.take() { editor.setProxyPassword(password: secret) }
    }

    func typePassword(_ value: String) {
        type(value, into: password)
    }

    func typeProxyPassword(_ value: String) {
        type(value, into: proxyPassword)
    }

    private func type(_ value: String, into buffer: SecretBuffer) {
        guard !busy, !same(value, buffer.value) else { return }
        changed()
        buffer.value = value
    }

    func commitPassword() {
        guard !busy, let secret = password.take() else { return }
        editor.setPassword(password: secret)
    }

    func commitProxyPassword() {
        guard !busy, let secret = proxyPassword.take() else { return }
        editor.setProxyPassword(password: secret)
    }

    var groupChoices: [Choice<String>] {
        [Choice(value: "", title: L("ui-editor-group-none"), identifier: "editor-group-none")]
            + editor.snapshot.options.groups.map { Choice(value: $0.id, title: $0.title, identifier: "editor-group-\($0.id)") }
    }

    func setGroup(_ id: String) {
        guard !busy, id != (editor.snapshot.group ?? "") else { return }
        changed(flushDrafts: true)
        editor.setText(field: .group, value: id)
    }

    var keepaliveChoices: [Choice<String>] {
        editor.snapshot.options.keepalives.map { Choice(value: $0.id, title: $0.title, identifier: "editor-keepalive-\($0.id)") }
    }

    var encodingChoices: [Choice<String>] {
        editor.snapshot.options.encodings.map { Choice(value: $0.id, title: $0.title, identifier: "editor-encoding-\($0.id)") }
    }

    func setKeepalive(_ id: String) {
        guard !busy, id != editor.snapshot.keepalive else { return }
        changed(flushDrafts: true)
        editor.setKeepalive(choice: id)
    }

    func setEncoding(_ id: String) {
        guard !busy, id != editor.snapshot.encoding else { return }
        changed(flushDrafts: true)
        editor.setEncoding(choice: id)
    }

    func setForwardAgent(_ on: Bool) {
        guard !busy, on != editor.snapshot.forwardAgent else { return }
        changed(flushDrafts: true)
        editor.setForwardAgent(on: on)
    }

    func setShellIntegration(_ on: Bool) {
        guard !busy, on != editor.snapshot.shellIntegration else { return }
        changed(flushDrafts: true)
        editor.setShellIntegration(on: on)
    }

    func setKeep(_ on: Bool) {
        guard !busy, on != editor.snapshot.keep else { return }
        changed(flushDrafts: true)
        editor.setKeep(on: on)
    }

    private var addable: [(choice: Choice<String>, auth: AuthChoice)] {
        let snapshot = editor.snapshot
        let entry = { (auth: AuthChoice, title: String, identifier: String) in
            let repeatable = if case .agentPath = auth { true } else { false }
            return (
                Choice(value: identifier, title: title, identifier: identifier, enabled: repeatable || !snapshot.auth.contains(auth)), auth
            )
        }
        return [entry(.password, L("ui-auth-password"), "editor-auth-add-password")]
            + snapshot.options.keys.map { entry(.key(id: $0.id), $0.title, "editor-auth-add-key-\($0.id)") }
            + [
                entry(.agent, L("ui-auth-agent"), "editor-auth-add-agent"),
                entry(.agentPath(path: ""), L("ui-auth-agent-path"), "editor-auth-add-agent-path"),
                entry(.keyboardInteractive, L("ui-auth-keyboard"), "editor-auth-add-keyboard"),
            ]
    }

    var authChoices: [Choice<String>] { addable.map(\.choice) }

    var authKind: AuthKind? {
        let snapshot = editor.snapshot
        if let picked, picked.over == snapshot.auth { return picked.kind }
        return editorAuthKind(auth: snapshot.auth)
    }

    var authSummary: String? {
        let snapshot = editor.snapshot
        guard !snapshot.auth.isEmpty, editorAuthKind(auth: snapshot.auth) == nil else { return nil }
        return snapshot.auth.map(authTitle).joined(separator: " · ")
    }

    var authKindChoices: [Choice<AuthKind?>] {
        [
            Choice(value: .password, title: L("ui-auth-password"), identifier: "editor-auth-kind-password"),
            Choice(value: .key, title: L("ui-editor-auth-key"), identifier: "editor-auth-kind-key"),
            Choice(value: .agent, title: L("ui-auth-agent"), identifier: "editor-auth-kind-agent"),
        ]
    }

    var keyChoices: [Choice<String>] {
        editor.snapshot.options.keys.map { Choice(value: $0.id, title: $0.title, identifier: "editor-key-\($0.id)") }
    }

    func pickAuth(_ kind: AuthKind) {
        guard !busy, kind != authKind else { return }
        let snapshot = editor.snapshot
        if let current = editorAuthKind(auth: snapshot.auth) { kept[current] = snapshot.auth }
        let auth: [AuthChoice]? = kept[kind] ?? {
            switch kind {
            case .password: [.password]
            case .agent: [.agent]
            case .key: keyChoices.first.map { [.key(id: $0.value)] }
            }
        }()
        guard let auth else {
            changed()
            picked = (kind, snapshot.auth)
            return
        }
        picked = nil
        if !auth.contains(.password) { password.clear() }
        changed(flushDrafts: true)
        editor.setAuth(auth: auth)
    }

    func setKey(_ id: String) {
        guard !busy, editor.snapshot.auth != [.key(id: id)] else { return }
        changed(flushDrafts: true)
        editor.setAuth(auth: [.key(id: id)])
    }

    func authTitle(_ auth: AuthChoice) -> String {
        switch auth {
        case .password: L("ui-auth-password")
        case .key(let id): editor.snapshot.options.keys.first { $0.id == id }?.title ?? id
        case .agent: L("ui-auth-agent")
        case .agentPath: L("ui-auth-agent-path")
        case .keyboardInteractive: L("ui-auth-keyboard")
        }
    }

    func addAuth(_ value: String) {
        guard !busy, let auth = addable.first(where: { $0.choice.value == value })?.auth else { return }
        changed(flushDrafts: true)
        editor.setAuth(auth: editor.snapshot.auth + [auth])
    }

    func moveAuth(_ index: Int, up: Bool) {
        let indices = editor.snapshot.auth.indices
        guard !busy, indices.contains(index), indices.contains(up ? index - 1 : index + 1) else { return }
        changed(flushDrafts: true)
        editor.setAuth(auth: editor.snapshot.auth.moved(at: index, up: up))
    }

    func removeAuth(_ index: Int) {
        guard !busy, editor.snapshot.auth.indices.contains(index) else { return }
        if editor.snapshot.auth[index] == .password { password.clear() }
        changed(flushDrafts: true)
        var auth = editor.snapshot.auth
        auth.remove(at: index)
        editor.setAuth(auth: auth)
    }

    func clearPassword() {
        guard !busy, editor.snapshot.hasPassword || !password.value.isEmpty else { return }
        password.clear()
        editor.setPassword(password: "")
        changed()
    }

    func clearProxyPassword() {
        guard !busy, editor.snapshot.hasProxyPassword || !proxyPassword.value.isEmpty else { return }
        proxyPassword.clear()
        editor.setProxyPassword(password: "")
        changed()
    }

    var jumpChoices: [Choice<String>] {
        let jump = editor.snapshot.jump
        return editor.snapshot.options.jumps.map {
            Choice(value: $0.id, title: $0.title, identifier: "editor-jump-add-\($0.id)", enabled: !jump.contains($0.id))
        }
    }

    func jumpTitle(_ id: String) -> String {
        editor.snapshot.options.jumps.first { $0.id == id }?.title ?? id
    }

    func jumpAddress(_ id: String) -> String {
        hosts.address(id: id)
    }

    func addJump(_ id: String) {
        guard !busy else { return }
        changed(flushDrafts: true)
        editor.setJump(jump: editor.snapshot.jump + [id])
    }

    func moveJump(_ index: Int, up: Bool) {
        let indices = editor.snapshot.jump.indices
        guard !busy, indices.contains(index), indices.contains(up ? index - 1 : index + 1) else { return }
        changed(flushDrafts: true)
        editor.setJump(jump: editor.snapshot.jump.moved(at: index, up: up))
    }

    func removeJump(_ index: Int) {
        guard !busy, editor.snapshot.jump.indices.contains(index) else { return }
        changed(flushDrafts: true)
        var jump = editor.snapshot.jump
        jump.remove(at: index)
        editor.setJump(jump: jump)
    }

    var proxyChoices: [Choice<ProxyKindInput?>] {
        [
            Choice(value: nil, title: L("ui-proxy-none"), identifier: "editor-proxy-none"),
            Choice(value: .socks5, title: "SOCKS5", identifier: "editor-proxy-socks5"),
            Choice(value: .http, title: "HTTP", identifier: "editor-proxy-http"),
        ]
    }

    func setProxyKind(_ kind: ProxyKindInput?) {
        guard !busy, kind != editor.snapshot.proxy?.kind else { return }
        if kind == nil { proxyPassword.clear() }
        changed(flushDrafts: true)
        guard let kind else {
            editor.setProxy(proxy: nil)
            return
        }
        let current = editor.snapshot.proxy
        editor.setProxy(proxy: ProxyInput(kind: kind, host: current?.host ?? "", port: current?.port ?? "", user: current?.user ?? ""))
    }

    func typeTag(_ text: String) {
        guard !busy else { return }
        if !same(text, tagText) { changed() }
        var parts = text.split(separator: ",", omittingEmptySubsequences: false).map(String.init)
        tagText = parts.removeLast()
        addTags(parts)
    }

    @discardableResult func submitTag() -> Bool {
        guard !busy else { return false }
        let text = tagText
        tagText = ""
        return addTags([text])
    }

    @discardableResult private func addTags(_ texts: [String]) -> Bool {
        let tags = editorTags(text: texts.joined(separator: ","))
        guard !tags.isEmpty else { return false }
        editor.setTags(tags: editor.snapshot.tags + tags)
        return true
    }

    func deleteTagBackward() -> Bool {
        guard !busy, tagText.isEmpty, !editor.snapshot.tags.isEmpty else { return false }
        removeTag(editor.snapshot.tags.count - 1)
        return true
    }

    func removeTag(_ index: Int) {
        guard !busy else { return }
        var tags = editor.snapshot.tags
        guard tags.indices.contains(index) else { return }
        tags.remove(at: index)
        editor.setTags(tags: tags)
        changed()
    }

    private var clearing: Confirmation? {
        guard let message = editor.snapshot.clearMessage else { return nil }
        return Confirmation(
            title: L("ui-editor-clear-confirm"), message: message, action: L("ui-save"), cancel: L("ui-keep-editing"),
            identifier: "editor-clear-credentials"
        )
    }

    private func submit() async -> String? {
        guard flush() else {
            reveal([.host])
            return nil
        }
        if let clearing, !(await confirmer.confirm(clearing)) { return nil }
        switch await app.ai.approving(using: confirmer, { await editor.save(approval: $0) }) {
        case .success(let id): return id
        case .failure(let error):
            let errors = editor.snapshot.errors
            if errors.isEmpty { actionError = error.message } else { reveal(errors.map(\.field)) }
            return nil
        }
    }

    func save() async -> Bool {
        guard pending == nil, removing == nil else { return false }
        saves += 1
        pending = .save
        defer { pending = nil }
        guard await submit() != nil else { return false }
        finish()
        return true
    }

    func saveAndConnect() async -> OpenResult? {
        guard pending == nil, removing == nil else { return nil }
        saves += 1
        pending = .connect
        defer { pending = nil }
        guard let id = await submit() else { return nil }
        return await connect(id)
    }

    private func connect(_ id: String) async -> OpenResult {
        let result = await hosts.open(id: id, editor: editor)
        switch result {
        case .connected: finish()
        case .editing: break
        case .failed(let message): actionError = message
        }
        return result
    }

    private func discards() async -> Bool {
        guard !busy else { return false }
        guard dirty else { return true }
        return await confirmer.confirm(Confirmation(
            title: L("ui-discard-confirm"), message: "", action: L("ui-discard"), cancel: L("ui-keep-editing"),
            identifier: "editor-discard"
        ))
    }

    func cancel() async {
        if await discards() { finish() }
    }

    func addWindowsHost() async {
        guard await discards() else { return }
        actionError = await app.windowsSetup.open(group: editor.snapshot.group).message
        guard app.windowsSetup.snapshot.open else { return }
        finish()
        window.sheet = .windowsSetup
    }

    func dismissed() {
        discardLocal()
        guard !finished else { return }
        finished = true
        editor.close()
    }

    private func finish() {
        discardLocal()
        finished = true
        editor.close()
        window.sheet = nil
    }

    private func discardLocal() {
        password.clear()
        proxyPassword.clear()
        drafts = [:]
        tagText = ""
    }

    func removeHostKey(_ key: HostKeyRow, from saves: Int) async {
        guard saves == self.saves, !busy, removing == nil else { return }
        let confirmation = Confirmation(
            title: L("ui-hostkey-remove-confirm"), message: key.fingerprint, action: L("ui-remove"), cancel: L("ui-cancel"),
            identifier: "hostkey-remove"
        )
        guard await confirmer.confirm(confirmation), saves == self.saves, !busy, removing == nil else { return }
        removing = key.fingerprint
        defer { removing = nil }
        failures[.hostKey(key.fingerprint)] = nil
        failures[.hostKey(key.fingerprint)] = await editor.removeHostKey(fingerprint: key.fingerprint).message
    }

    func deploy(_ row: DeploymentRow, _ action: DeploymentAction) async {
        guard !busy, deploying == nil else { return }
        deploying = row.id
        defer { deploying = nil }
        failures[.deployment(row.id)] = nil
        failures[.deployment(row.id)] = await editor.deploymentAction(deployment: row.id, action: action).message
    }

    func revoke(_ row: DeploymentRow) async {
        guard !busy, deploying == nil, let connection = editor.snapshot.id else { return }
        deploying = row.id
        defer { deploying = nil }
        failures[.deployment(row.id)] = nil
        let label = "\(editor.snapshot.name) · \(row.keyName)"
        failures[.deployment(row.id)] = await flow.revoke(connection: connection, deployment: row.id, label: label).failure
    }
}
