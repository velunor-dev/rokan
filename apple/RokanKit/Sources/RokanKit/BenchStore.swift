// The selected stages belong to the run, so every window can reopen the same progress view.
import Observation
import RokanCore

@MainActor @Observable public final class BenchStore: SnapshotStore<[String: BenchEntry]> {
    private let model: any BenchProtocol

    public init(_ model: any BenchProtocol, bridge: Bridge) {
        self.model = model
        super.init(bridge, .monitor, .app) {
            Dictionary(uniqueKeysWithValues: model.snapshot().entries.map { ($0.connection, $0) })
        }
    }

    public func state(_ id: String) -> BenchState? {
        snapshot[id]?.state
    }

    public func availability(_ id: String) -> BenchAvailability {
        model.availability(connection: id)
    }

    public func history(_ id: String) -> [BenchRecord] {
        model.history(connection: id)
    }

    public func compare(_ id: String) -> BenchComparison {
        _ = snapshot
        return model.compare(connection: id)
    }

    public func table(_ records: [Int64]) -> [BenchRow] {
        model.table(recordIds: records)
    }

    public func options(_ id: String, net: Bool = false) -> BenchOptions {
        model.options(connection: id, net: net)
    }

    public func start(_ id: String, options: BenchOptions) async throws {
        try await model.startOptions(connection: id, options: options)
        updateSnapshot()
    }

    public func cancel(_ id: String) {
        model.cancel(connection: id)
        updateSnapshot()
    }

    public func copy(_ records: [Int64], to board: any Pasteboard) {
        let text = model.reportsText(recordIds: records)
        if !text.isEmpty { board.copy(text) }
    }
}
