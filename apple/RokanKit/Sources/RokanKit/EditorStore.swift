// Connection editor bridge. For both password setters nil leaves the pending change untouched, an empty
// string clears the secret and other text replaces it. Pass Rust's option IDs unchanged. Keep field errors
// in the snapshot and preserve structured save and deployment failures for EditorModel. Connection tests
// return before completion and publish the result through the snapshot.
import Observation
import RokanCore

@MainActor @Observable public final class EditorStore: SnapshotStore<EditorSnapshot>, SnapshotModel {
    public let editor: any EditorProtocol

    public init(editor: any EditorProtocol, bridge: Bridge) {
        self.editor = editor
        super.init(bridge, .editor, read: editor.state)
    }

    @discardableResult public func open(id: String?, group: String?) async -> Result<Void, StoreError> {
        await attempt { try await editor.open(id: id, group: group) }
    }

    @discardableResult public func duplicate(id: String) async -> Result<Void, StoreError> {
        await attempt { try await editor.duplicate(id: id) }
    }

    @discardableResult public func save(approval: MoveApproval? = nil) async -> Result<String, StoreError> {
        await attempt { try await editor.save(approval: approval) }
    }

    @discardableResult public func removeHostKey(fingerprint: String) async -> Result<Void, StoreError> {
        await attempt { try await editor.removeHostKey(fingerprint: fingerprint) }
    }

    @discardableResult public func deploymentAction(deployment: String, action: DeploymentAction) async -> Result<Void, StoreError> {
        await attempt { try await editor.deploymentAction(deployment: deployment, action: action) }
    }

    public func close() {
        editor.close()
        refresh()
    }

    public func setText(field: EditorField, value: String) {
        editor.setText(field: field, value: value)
        refresh()
    }

    public func setAuth(auth: [AuthChoice]) {
        editor.setAuth(auth: auth)
        refresh()
    }

    public func setJump(jump: [String]) {
        editor.setJump(jump: jump)
        refresh()
    }

    public func setProxy(proxy: ProxyInput?) {
        editor.setProxy(proxy: proxy)
        refresh()
    }

    public func setTags(tags: [String]) {
        editor.setTags(tags: tags)
        refresh()
    }

    public func setPassword(password: String?) {
        editor.setPassword(password: password)
        refresh()
    }

    public func setProxyPassword(password: String?) {
        editor.setProxyPassword(password: password)
        refresh()
    }

    public func setKeepalive(choice: String) {
        editor.setKeepalive(choice: choice)
        refresh()
    }

    public func setEncoding(choice: String) {
        editor.setEncoding(choice: choice)
        refresh()
    }

    public func setForwardAgent(on: Bool) {
        editor.setForwardAgent(on: on)
        refresh()
    }

    public func setShellIntegration(on: Bool) {
        editor.setShellIntegration(on: on)
        refresh()
    }

    public func setKeep(on: Bool) {
        editor.setKeep(on: on)
        refresh()
    }

    @discardableResult public func test() -> [EditorField] {
        defer { refresh() }
        return editor.test()
    }

    public func cancelTest() {
        editor.cancelTest()
        refresh()
    }
}
