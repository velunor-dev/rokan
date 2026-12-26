// The log's lock notification carries a redacted snapshot and its unlock notification restores the history.
// Check Rust's current lock before acknowledging alerts, even if the main actor has yet to receive the lock change.
import Observation
import RokanCore

@MainActor @Observable public final class ActivityStore: SnapshotStore<ActivityLogSnapshot> {
    private let log: ActivityLog
    private let app: AppModel

    public init(log: ActivityLog, bridge: Bridge, app: AppModel) {
        self.log = log
        self.app = app
        super.init(bridge, .activity, read: log.state)
    }

    public func setAlertsOnly(_ alertsOnly: Bool) {
        log.setAlertsOnly(alertsOnly: alertsOnly)
        updateSnapshot()
    }

    public func seen() {
        guard !app.lockedNow else { return }
        log.seen()
        updateSnapshot()
    }
}
