// Observable snapshot base. Stores with companion state can supply the initial snapshot to avoid a second
// read and refresh both from the same notification.
import Observation
import RokanCore

@MainActor @Observable public class SnapshotStore<State: Equatable> {
    public private(set) var snapshot: State
    private let read: () -> State

    init(_ bridge: Bridge, _ models: ModelId..., initial: State? = nil, read: @escaping () -> State) {
        self.read = read
        snapshot = initial ?? read()
        bridge.on(models) { [weak self] in self?.updateSnapshot() }
    }

    func updateSnapshot() {
        let next = read()
        if next != snapshot { snapshot = next }
    }
}

@MainActor protocol SnapshotModel: ModelStore {
    func updateSnapshot()
}

extension SnapshotModel {
    func refresh() { updateSnapshot() }
}
