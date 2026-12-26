// The dialog that adds a Windows computer. The core holds what is entered and writes every text. A change is read back in
// the same turn, so a field never shows its previous text.
import Observation
import RokanCore

@MainActor @Observable public final class WindowsSetupStore: SnapshotStore<SetupSnapshot>, SnapshotModel {
    private let model: any WindowsSetupProtocol

    public init(_ model: any WindowsSetupProtocol, bridge: Bridge) {
        self.model = model
        super.init(bridge, .windowsSetup, read: model.state)
    }

    public func open(group: String?) async -> Result<Void, StoreError> {
        await attempt { try await model.open(group: group) }
    }

    public func update(_ change: (any WindowsSetupProtocol) -> Void) {
        change(model)
        refresh()
    }

    public func save(connect: Bool, approval: MoveApproval?) async -> Result<String?, StoreError> {
        await attempt { try await model.save(connect: connect, approval: approval) }
    }
}
