// Temporary secret input. Keep it out of logs and accessibility values. Taking an empty buffer returns nil.
// Clear on cancellation, dismissal and step changes.
// shortcut: Swift and UniFFI string copies of sudo and login passwords cannot be wiped,
// use zeroizing byte buffers across the bridge if residual process memory must be protected.
import Observation

@MainActor @Observable public final class SecretBuffer {
    public var value = ""

    public init() {}

    public func take() -> String? {
        defer { clear() }
        return value.isEmpty ? nil : value
    }

    public func clear() {
        if !value.isEmpty { value = "" }
    }
}
