// Command history and dispatch. Reload on every unlock because Rust clears history on lock. Sending reports
// terminal acceptance synchronously. Persistence finishes independently through command notifications.
import Observation
import RokanCore

@MainActor @Observable public final class CommandsStore: SnapshotStore<CommandsSnapshot>, SnapshotModel {
    public let commands: any CommandsProtocol

    public init(commands: any CommandsProtocol, bridge: Bridge) {
        self.commands = commands
        super.init(bridge, .commands, read: commands.state)
    }

    @discardableResult public func reload() async -> Result<Void, StoreError> {
        await attempt { try await commands.reload() }
    }

    @discardableResult public func delete(id: String) async -> Result<Void, StoreError> {
        await attempt { try await commands.delete(id: id) }
    }

    @discardableResult public func clear() async -> Result<Void, StoreError> {
        await attempt { try await commands.clear() }
    }
}
