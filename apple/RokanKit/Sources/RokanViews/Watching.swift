// Report terminal visibility to Rust, which decides which notices count as seen. Always send the initial
// value. The app must report activation and key-window changes separately from observed model changes.
// A covering sheet or maximized bottom dock prevents watching even on the terminal page.
import Observation
import RokanCore
import RokanKit

@MainActor public final class Watching {
    private let sessions: Sessions
    private let model: AppModel
    private let window: WindowState
    private let isAppActive: () -> Bool
    private let isWindowKey: () -> Bool
    private var reported: Bool?

    public init(sessions: Sessions, model: AppModel, window: WindowState, isAppActive: @escaping () -> Bool, isWindowKey: @escaping () -> Bool) {
        self.sessions = sessions
        self.model = model
        self.window = window
        self.isAppActive = isAppActive
        self.isWindowKey = isWindowKey
    }

    public func update() {
        let on = isAppActive() && isWindowKey() && window.visible && !model.lock.locked && model.page == .terminal
            && !window.maximized.contains(WindowState.layoutPage(.terminal)!)
        guard on != reported else { return }
        reported = on
        sessions.setWatched(on: on)
    }

    public func observe() {
        withObservationTracking {
            _ = (model.page, model.lock, window.visible, window.maximized)
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.observe()
                self.update()
            }
        }
    }
}
