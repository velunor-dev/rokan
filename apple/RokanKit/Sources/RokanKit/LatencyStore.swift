// The core writes every number and text. A change is read back in the same turn, so a text that was just entered never
// shows its previous state. The panels, the matrix and the widgets are read where they are drawn, `version` renews them.
//
// The core drops all claims when it locks. A claim remembers the generation it was made in, so that what a view leaves
// behind after a lock cannot end the claim of its successor.
//
// The popover of the matrix is open while `opened` names the cell it belongs to. closeCell() is the only way to end it, so
// the core is told once, whoever closes it.
import Observation
import RokanCore

public enum LatencyClaim: Equatable, Sendable {
    case host(String)
    case matrix
}

public struct LatencyPair: Equatable, Sendable {
    public let from: String
    public let to: String

    public init(from: String, to: String) {
        (self.from, self.to) = (from, to)
    }
}

@MainActor @Observable public final class LatencyStore {
    public private(set) var form: LatencyForm?
    public private(set) var mutual: LatencyMutual?
    public private(set) var opened: LatencyPair?
    public private(set) var cell: LatencyCellDetail?
    private var version = 0
    private let model: any LatencyProtocol

    public init(_ model: any LatencyProtocol, bridge: Bridge) {
        self.model = model
        bridge.on([.latency]) { [weak self] in self?.refresh() }
    }

    public func panel(_ connection: String) -> LatencyPanel {
        _ = (version, Labels.shared.language)
        return model.panel(connection: connection)
    }

    public func source(_ connection: String) -> LatencySource {
        _ = (version, Labels.shared.language)
        return model.source(connection: connection)
    }

    public func matrix(_ hosts: [String]) -> LatencyMatrix {
        _ = (version, Labels.shared.language)
        return model.matrix(hosts: hosts)
    }

    public func hover(_ connection: String, _ index: UInt32) -> LatencyReading? {
        model.hover(connection: connection, index: index)
    }

    public func hoverSource(_ connection: String, _ index: UInt32) -> LatencyReading? {
        model.hoverSource(connection: connection, index: index)
    }

    public func hoverCell(_ index: UInt32) -> LatencyReading? {
        model.hoverCell(index: index)
    }

    public func deletion(_ connection: String, _ id: UInt32) -> LatencyDeletion? {
        model.delete(connection: connection, id: id)
    }

    public func update(_ change: (any LatencyProtocol) -> Void) {
        change(model)
        refresh()
    }

    public func openCell(_ pair: LatencyPair) {
        opened = pair
        showWay(pair)
    }

    public func showWay(_ way: LatencyPair) {
        guard let cell = model.cell(from: way.from, to: way.to) else { return closeCell() }
        if cell != self.cell { self.cell = cell }
    }

    public func closeCell() {
        guard opened != nil else { return }
        (opened, cell) = (nil, nil)
        model.closeCell()
    }

    public func claim(_ claim: LatencyClaim) {
        switch claim {
        case .host(let connection): model.claim(connection: connection)
        case .matrix: model.claimMatrix(on: true)
        }
    }

    public func release(_ claim: LatencyClaim) {
        switch claim {
        case .host(let connection): model.release(connection: connection)
        case .matrix: model.claimMatrix(on: false)
        }
    }

    public func installAgent(_ connection: String) {
        Task { await model.installAgent(connection: connection) }
    }

    private func refresh() {
        version += 1
        let (form, mutual) = (model.form(), model.mutual())
        if form != self.form { self.form = form }
        if mutual != self.mutual { self.mutual = mutual }
        if let way = cell?.ways.first(where: \.chosen) { showWay(LatencyPair(from: way.from, to: way.to)) }
    }
}
