// Key management and deployment store. Forward the endpoint shown at selection time for Rust to revalidate.
// Keep recovery words out of diagnostic output.
import Observation
import RokanCore

extension RecoveryKey: CustomDebugStringConvertible, CustomReflectable {
    public var debugDescription: String { "RecoveryKey(<redacted>)" }
    public var customMirror: Mirror { Mirror(self, children: [:]) }
}

@MainActor @Observable public final class KeysStore: SnapshotStore<KeysSnapshot>, SnapshotModel {
    public let keys: any KeysProtocol

    public init(keys: any KeysProtocol, bridge: Bridge) {
        self.keys = keys
        super.init(bridge, .keys, read: keys.state)
    }

    @discardableResult public func reload() async -> Result<Void, StoreError> {
        await attempt { try await keys.reload() }
    }

    public func select(id: String) {
        keys.select(id: id)
        refresh()
    }

    @discardableResult public func generate(name: String) async -> Result<String, StoreError> {
        await attempt { try await keys.generate(name: name) }
    }

    @discardableResult public func `import`(name: String, text: String, passphrase: String?) async -> Result<Void, StoreError> {
        await attempt { try await keys.import(name: name, text: text, passphrase: passphrase) }
    }

    @discardableResult public func rename(id: String, name: String) async -> Result<Void, StoreError> {
        await attempt { try await keys.rename(id: id, name: name) }
    }

    @discardableResult public func removeKnownHost(_ row: KnownHostRow) async -> Result<Void, StoreError> {
        await attempt { try await keys.removeKnownHost(host: row.host, port: row.port, fingerprint: row.fingerprint) }
    }

    @discardableResult public func deploy(key: String, connection: String, target: String) async -> Result<Void, StoreError> {
        await attempt { try await keys.deploy(key: key, connection: connection, target: target) }
    }

    @discardableResult public func deploymentAction(deployment: String, action: DeploymentAction) async -> Result<Void, StoreError> {
        await attempt { try await keys.deploymentAction(deployment: deployment, action: action) }
    }

    public func changeRootStart(password: String?) async -> Result<RecoveryKey, StoreError> {
        await attempt { try await keys.changeRootStart(password: password) }
    }

    public func changeRootConfirm() async -> Result<RootChangeOutcome, StoreError> {
        await attempt { try await keys.changeRootConfirm() }
    }

    public func changeRootCancel() {
        keys.changeRootCancel()
    }
}
