// The core writes every text of the costs and checks what is entered. A change is read back in the same turn, so a field
// never shows its previous text. Typing leaves the version of the costs alone, so it reads only the form again. The costs of
// one host are read where they are shown; the snapshot renews them, because its version grows with every other change.
import Observation
import RokanCore

@MainActor @Observable public final class CostsStore: SnapshotStore<CostsSnapshot>, SnapshotModel {
    public private(set) var form: CostForm?
    private let costs: any CostsProtocol

    public init(costs: any CostsProtocol, bridge: Bridge) {
        self.costs = costs
        form = costs.form()
        super.init(bridge, .costs, read: costs.state)
    }

    override func updateSnapshot() {
        if costs.version() != snapshot.version { super.updateSnapshot() }
        let next = costs.form()
        if next != form { form = next }
    }

    public func update(_ change: (any CostsProtocol) -> Void) {
        change(costs)
        refresh()
    }

    public func host(_ connection: String) -> HostCosts? {
        _ = snapshot.version
        return costs.forHost(connection: connection)
    }

    public func deletion(_ id: String) -> CostDeletion? {
        costs.deletion(id: id)
    }

    public func delete(_ id: String) async -> Result<Void, StoreError> {
        await attempt { try await costs.delete(id: id) }
    }

    public func reload() async {
        await costs.reload()
        refresh()
    }
}
