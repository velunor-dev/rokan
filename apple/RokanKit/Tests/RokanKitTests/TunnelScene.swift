// The forwards between servers as the tests of their dialog, their list and their topology use them.
// RecordingTunnels counts the buttons whose effect shows late or not at all, and changes what the views are given.
import os
import RokanCore
@testable import RokanKit
import Testing

final class RecordingTunnels: Tunnels, @unchecked Sendable {
    let calls = OSAllocatedUnfairLock(initialState: [String]())
    let acted = OSAllocatedUnfairLock(initialState: [String]())
    let changes = OSAllocatedUnfairLock<(form: (@Sendable (inout TunnelForm) -> Void)?, list: (@Sendable (inout HostForwardsView) -> Void)?,
                                              topology: (@Sendable (inout Topology) -> Void)?,
                                              detail: (@Sendable (inout TopologyDetail) -> Void)?)>(initialState: (nil, nil, nil, nil))

    override func form() -> TunnelForm? {
        var form = super.form()
        if form != nil { changes.withLock { $0.form }?(&form!) }
        return form
    }

    override func forwards(connection: String) -> HostForwardsView {
        var list = super.forwards(connection: connection)
        changes.withLock { $0.list }?(&list)
        return list
    }

    override func keepWaiting() {
        calls.withLock { $0.append("wait") }
        super.keepWaiting()
    }

    override func topology(hosts: [String]) -> Topology {
        var topology = super.topology(hosts: hosts)
        changes.withLock { $0.topology }?(&topology)
        return topology
    }

    override func topologyDetail() -> TopologyDetail? {
        var detail = super.topologyDetail()
        if detail != nil { changes.withLock { $0.detail }?(&detail!) }
        return detail
    }

    override func claimTopology(on: Bool) {
        calls.withLock { $0.append("topology \(on)") }
        super.claimTopology(on: on)
    }

    override func openBetween(entry: String, target: String?) {
        calls.withLock { $0.append("open \(entry) \(target ?? "-")") }
        super.openBetween(entry: entry, target: target)
    }

    override func act(connection: String, action: HostForwardAction) -> ManageJump? {
        acted.withLock { $0.append(connection) }
        return super.act(connection: connection, action: action)
    }

    override func retry() {
        calls.withLock { $0.append("retry") }
        super.retry()
    }
}

final class TunnelApp: RokanCore.App, @unchecked Sendable {
    let recording = OSAllocatedUnfairLock<RecordingTunnels?>(initialState: nil)

    override func tunnels() -> Tunnels {
        recording.withLock {
            let tunnels = $0 ?? RecordingTunnels(unsafeFromHandle: super.tunnels().uniffiCloneHandle())
            $0 = tunnels
            return tunnels
        }
    }
}

extension StoreScene {
    var recorder: RecordingTunnels { fixture.app.tunnels() as! RecordingTunnels }

    func id(_ name: String) throws -> String {
        try #require(stores.hosts.commandTargets().first { $0.name == name }).id
    }
}
