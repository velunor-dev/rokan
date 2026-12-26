// Coordinates wake handling and App Nap activity for SSH sessions and pins.
// Register Bridge callbacks after the stores so activity decisions see refreshed snapshots.
// Tests can substitute a private notification center and activity holder.
import AppKit
import RokanCore
import RokanKit

struct ActivityHolder {
    let begin: @MainActor () -> any NSObjectProtocol
    let end: @MainActor (any NSObjectProtocol) -> Void

    static let process = ActivityHolder(
        begin: { ProcessInfo.processInfo.beginActivity(options: .userInitiatedAllowingIdleSystemSleep, reason: "SSH sessions and pinned servers") },
        end: { ProcessInfo.processInfo.endActivity($0) }
    )
}

@MainActor final class SystemEvents {
    private let activity: ActivityHolder
    private let center: NotificationCenter
    private let observer: any NSObjectProtocol
    private var held: (any NSObjectProtocol)?

    init(center: NotificationCenter, woke: @escaping @MainActor () -> Void, pinsWoke: @escaping @MainActor () -> Void = {}, activity: ActivityHolder = .process) {
        self.activity = activity
        self.center = center
        observer = center.addObserver(forName: NSWorkspace.didWakeNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated {
                woke()
                pinsWoke()
            }
        }
    }

    isolated deinit {
        center.removeObserver(observer)
        if let held { activity.end(held) }
    }

    func observe(stores: Stores, bridge: Bridge) {
        let sync: @MainActor () -> Void = { [weak self, sessions = stores.sessions, pins = stores.pins] in
            self?.update(sessions.snapshot.sessions, hasPins: !pins.snapshot.rows.isEmpty)
        }
        sync()
        bridge.on(.sessions, sync)
        bridge.on(.pins, sync)
    }

    func update(_ sessions: [SessionView], hasPins: Bool) {
        let needed = hasPins || Self.needsActivity(sessions)
        if needed, held == nil {
            held = activity.begin()
        } else if !needed, let held {
            activity.end(held)
            self.held = nil
        }
    }

    static func needsActivity(_ sessions: [SessionView]) -> Bool {
        sessions.contains { session in
            guard case .ssh = session.target else { return false }
            switch session.status {
            case .connecting, .connected, .disconnected, .reconnecting: return true
            case .failed, .exited: return false
            }
        }
    }
}
