// Remote clipboard writes (OSC 52, Listener.clipboard through Bridge.onClipboard) reach `write` only while the app is
// active, its main window is key and Sessions.acceptClipboard says the session and generation are live, the app is
// unlocked and writing is allowed in settings. The app passes NSApp.isActive, its main window and NSPasteboard.general;
// tests pass their own closures. Remote clipboard reads are refused by the core.
import RokanCore

@MainActor public final class ClipboardGate {
    private let sessions: Sessions
    private let isAppActive: () -> Bool
    private let isWindowKey: () -> Bool
    private let write: (String) -> Void

    public init(sessions: Sessions, isAppActive: @escaping () -> Bool, isWindowKey: @escaping () -> Bool, write: @escaping (String) -> Void) {
        self.sessions = sessions
        self.isAppActive = isAppActive
        self.isWindowKey = isWindowKey
        self.write = write
    }

    public func handle(session: String, generation: UInt64, text: String) {
        guard isAppActive(), isWindowKey(), sessions.acceptClipboard(session: session, generation: generation) else { return }
        write(text)
    }
}
