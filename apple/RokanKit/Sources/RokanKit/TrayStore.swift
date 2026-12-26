import Observation
import RokanCore

@MainActor @Observable public final class TrayStore: SnapshotStore<TraySnapshot>, ModelStore {
    let model: any TrayProtocol

    public init(tray: any TrayProtocol, bridge: Bridge) {
        model = tray
        super.init(bridge, .tray, read: tray.state)
    }

    public func refresh() { updateSnapshot() }
}
