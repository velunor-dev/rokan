// One registration of a terminal's frame waker (rokan_term_set_waker). C keeps a retained reference
// (Unmanaged.passRetained) as the callback context; the callback is a non-capturing @convention(c) trampoline that
// calls fire() on whichever thread published the frame (the caller's own thread for feed and mock_feed). fire() never
// calls into the terminal: it queues at most one main-queue block at a time (the pending flag) that hands the
// registration number to the view, and the view ignores a number that is no longer its current registration, so a wake
// queued before a rebind or close never resumes the pump (isPending tells whether a block is queued). clear()
// unregisters (the C call returns after any running callback, and the callback is never called again) and only then
// drops C's reference.
import Foundation
import os
import rokan_appFFI

final class Waker: Sendable {
    let registration: UInt64
    private let resume: @MainActor @Sendable (UInt64) -> Void
    private let pending = OSAllocatedUnfairLock(initialState: false)

    private init(registration: UInt64, resume: @escaping @MainActor @Sendable (UInt64) -> Void) {
        self.registration = registration
        self.resume = resume
    }

    var isPending: Bool {
        pending.withLock { $0 }
    }

    static func register(on raw: OpaquePointer, registration: UInt64, resume: @escaping @MainActor @Sendable (UInt64) -> Void) -> Waker {
        let waker = Waker(registration: registration, resume: resume)
        rokan_term_set_waker(raw, { ctx in
            Unmanaged<Waker>.fromOpaque(ctx!).takeUnretainedValue().fire()
        }, Unmanaged.passRetained(waker).toOpaque())
        return waker
    }

    func clear(on raw: OpaquePointer) {
        rokan_term_set_waker(raw, nil, nil)
        Unmanaged.passUnretained(self).release()
    }

    func fire() {
        let first = pending.withLock { pending in
            defer { pending = true }
            return !pending
        }
        guard first else { return }
        DispatchQueue.main.async { [self] in
            pending.withLock { $0 = false }
            MainActor.assumeIsolated { resume(registration) }
        }
    }
}
