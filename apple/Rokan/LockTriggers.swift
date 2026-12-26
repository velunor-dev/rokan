// Automatic locking on idle, sleep and screen lock. Forward triggers even while locked because Rust must
// invalidate any unlock already deriving a key. Use common run-loop modes so menus and modal alerts cannot
// defer idle checks. Tests supply private notification centers and simulated idle time.
// shortcut: com.apple.screenIsLocked is not in the SDK, only observed behaviour; if a macOS release stops posting it,
// the screen lock is caught only when the displays sleep, until there is a public screen lock notification.
import AppKit
import RokanCore
import RokanKit

@MainActor final class LockTriggers {
    private let model: AppModel
    private let idleSeconds: @MainActor () -> TimeInterval
    private var observers: [(NotificationCenter, any NSObjectProtocol)] = []
    private var timer: Foundation.Timer?

    init(model: AppModel, workspace: NotificationCenter, distributed: NotificationCenter, idleSeconds: @escaping @MainActor () -> TimeInterval) {
        self.model = model
        self.idleSeconds = idleSeconds
        let sleeps: [(NotificationCenter, Notification.Name)] = [
            (workspace, NSWorkspace.willSleepNotification), (workspace, NSWorkspace.screensDidSleepNotification),
            (distributed, Notification.Name("com.apple.screenIsLocked")),
        ]
        for (center, name) in sleeps {
            let observer = center.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.slept() }
            }
            observers.append((center, observer))
        }
        let timer = Foundation.Timer(timeInterval: TimeInterval(lockPollSeconds()), repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.check() }
        }
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    isolated deinit {
        for (center, observer) in observers { center.removeObserver(observer) }
        timer?.invalidate()
    }

    func check() {
        let settings = model.settings.snapshot
        guard shouldLock(trigger: .idle, password: model.lock.password, idleMinutes: settings.lockIdleMinutes,
                         onSleep: settings.lockOnSleep, idleSecs: UInt64(max(0, idleSeconds()))) else { return }
        lock()
    }

    private func slept() {
        let settings = model.settings.snapshot
        guard shouldLock(trigger: .sleep, password: model.lock.password, idleMinutes: settings.lockIdleMinutes,
                         onSleep: settings.lockOnSleep, idleSecs: 0) else { return }
        lock()
    }

    private func lock() {
        Task { await model.lockApp() }
    }
}
