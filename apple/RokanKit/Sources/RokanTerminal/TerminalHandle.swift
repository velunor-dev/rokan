// One reference to a session's terminal (rokan_term.h), taken from Sessions.terminalHandle or adopted as already
// retained (init(retained:), each handle of Sessions.syncHandles) and dropped in deinit.
// Frames are acquired and released inside withFrame, so neither a frame nor a pointer into it outlives the call;
// after the session closed, acquire returns NULL and withFrame returns nil. Input and frame calls stay on the main
// thread (the C interface wants one input thread).
import RokanCore
import rokan_appFFI

@MainActor public final class TerminalHandle {
    public let raw: OpaquePointer

    public convenience init?(sessions: Sessions, session: String) {
        guard let handle = sessions.terminalHandle(session: session) else { return nil }
        self.init(retained: handle)
    }

    public init?(retained handle: UInt64) {
        guard let raw = OpaquePointer(bitPattern: UInt(handle)) else { return nil }
        self.raw = raw
    }

    isolated deinit {
        rokan_term_release(raw)
    }

    public func withFrame<R>(_ body: (UnsafePointer<RokanFrame>) -> R) -> R? {
        guard let frame = rokan_term_acquire(raw) else { return nil }
        defer { rokan_frame_release(frame) }
        return body(frame)
    }
}
