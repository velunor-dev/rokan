// Rust returns the route it actually opened. An expired alert raises the window
// without changing a maximized dock, even when the terminal page is already active.
import RokanCore

public enum MonitorNotice {
    @MainActor @discardableResult public static func open(
        _ id: String, model: AppModel, sessions: SessionsStore, raise: (_ restoreTerminal: Bool) -> Void
    ) -> Bool {
        let route = model.app.openMonitorNotice(id: id)
        switch route {
        case .unknown: return false
        case .raise: raise(false)
        case .terminal, .connect:
            if route != .terminal(focus: nil) { sessions.error = nil }
            sessions.refresh()
            model.refresh()
            raise(true)
        }
        return true
    }
}
