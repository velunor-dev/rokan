// The core decides and words everything about the forwards between two servers. A change is read back in the same turn,
// so a text that was just entered never shows its previous state. The list also follows the management page, which holds
// the forwards of the firewall, the tab and the selection.
//
// The topology also follows the hosts: choosing one lets go of the selected line, and only the hosts tell of it.
import Foundation
import Observation
import RokanCore

@MainActor @Observable public final class TunnelStore {
    public private(set) var form: TunnelForm?
    private var version = 0
    private var hosts = 0
    @ObservationIgnored private var topologyOwner: UUID?
    private let model: any TunnelsProtocol

    public init(_ model: any TunnelsProtocol, bridge: Bridge) {
        self.model = model
        bridge.on([.tunnels, .manage]) { [weak self] in self?.refresh() }
        bridge.on(.hosts) { [weak self] in self?.hosts += 1 }
    }

    public func forwards(_ connection: String) -> HostForwardsView {
        _ = (version, Labels.shared.language)
        return model.forwards(connection: connection)
    }

    public func topology(_ shown: [String]) -> Topology {
        _ = (version, hosts, Labels.shared.language)
        return model.topology(hosts: shown)
    }

    public func topologyDetail() -> TopologyDetail? {
        _ = (version, hosts, Labels.shared.language)
        return model.topologyDetail()
    }

    public func claimTopology(_ owner: UUID) {
        topologyOwner = owner
        model.claimTopology(on: true)
    }

    public func releaseTopology(_ owner: UUID) {
        if owner == topologyOwner { model.claimTopology(on: false) }
    }

    public func dropLabel(_ entry: String, _ target: String) -> String {
        model.dropLabel(entry: entry, target: target)
    }

    public func update(_ change: (any TunnelsProtocol) -> Void) {
        change(model)
        refresh()
    }

    public func act(_ connection: String, _ action: HostForwardAction) -> ManageJump? {
        defer { refresh() }
        return model.act(connection: connection, action: action)
    }

    public func installAgent(_ connection: String) {
        Task { await model.installAgent(connection: connection) }
    }

    private func refresh() {
        version += 1
        let form = model.form()
        if form != self.form { self.form = form }
    }
}
