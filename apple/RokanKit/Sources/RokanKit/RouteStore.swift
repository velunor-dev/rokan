// A change is read back in the same turn, so a text that was just entered never shows its previous state.
import Observation
import RokanCore

@MainActor @Observable public final class RouteStore: SnapshotStore<RouteSnapshot?> {
    private let model: any RouteTestProtocol

    public init(_ model: any RouteTestProtocol, bridge: Bridge) {
        self.model = model
        super.init(bridge, .route) { model.snapshot() }
    }

    public func update(_ change: (any RouteTestProtocol) -> Void) {
        change(model)
        updateSnapshot()
    }

    public func installAgent(_ side: RouteSide) {
        Task { await model.installAgent(side: side) }
    }

    public func copy(to board: any Pasteboard) {
        board.copy(model.copyText())
    }
}
