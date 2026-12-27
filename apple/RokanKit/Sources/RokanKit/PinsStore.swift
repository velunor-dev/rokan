import Observation
import RokanCore

@MainActor @Observable public final class PinsStore: SnapshotStore<PinsSnapshot>, ModelStore {

    private let pins: any PinsProtocol

    public init(pins: any PinsProtocol, bridge: Bridge) {
        self.pins = pins
        super.init(bridge, .pins, read: pins.state)
    }

    public func refresh() { updateSnapshot() }

    @discardableResult public func pin(_ connection: String) async -> Result<Void, StoreError> {
        await attempt { try await pins.pin(connection: connection) }
    }

    @discardableResult public func unpin(_ connection: String) async -> Result<Void, StoreError> {
        await attempt { try await pins.unpin(connection: connection) }
    }

    @discardableResult public func move(_ connection: String, to: UInt32) async -> Result<Void, StoreError> {
        await attempt { try await pins.movePin(connection: connection, to: to) }
    }

    @discardableResult public func setStyle(_ style: PinStyle) async -> Result<Void, StoreError> {
        await attempt { try await pins.setStyle(style: style) }
    }

    @discardableResult public func setMetrics(_ metrics: [PinMetric]) async -> Result<Void, StoreError> {
        await attempt { try await pins.setMetrics(metrics: metrics) }
    }

    @discardableResult public func setMetricOrder(_ order: [PinMetric]) async -> Result<Void, StoreError> {
        await attempt { try await pins.setMetricOrder(order: order) }
    }

    @discardableResult public func setShowNames(_ show: Bool) async -> Result<Void, StoreError> {
        await attempt { try await pins.setShowNames(show: show) }
    }

    @discardableResult public func setHideWhenLocked(_ hide: Bool) async -> Result<Void, StoreError> {
        await attempt { try await pins.setHideWhenLocked(hide: hide) }
    }

    @discardableResult public func setHideDefault(_ hide: Bool) async -> Result<Void, StoreError> {
        await attempt { try await pins.setHideDefault(hide: hide) }
    }

    public func retry(_ connection: String) {
        pins.retry(connection: connection)
        refresh()
    }

    public func systemWoke() {
        pins.systemWoke()
        refresh()
    }
}
