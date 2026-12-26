// Bridge turns Rust Listener callbacks, which arrive on Rust threads, into main-actor callbacks per model. Relay
// collects changed ModelIds in a lock; the first change into an empty set schedules one flush, so a burst of
// notifications costs one main-thread turn. flush takes the whole set at once and runs each model's callbacks in
// registration order (order between models in one batch is unspecified), then syncs Labels. Rust releases its locks
// before notifying, so callbacks may call a model's state() synchronously. A remote clipboard write (Listener.clipboard)
// is scheduled on its own and handed unchanged to the onClipboard handler on the main thread.
import Foundation
import os
import RokanCore

@MainActor public final class Bridge {
    private let relay: Relay
    private var callbacks: [ModelId: [@MainActor () -> Void]] = [:]
    private var clipboardHandler: (@MainActor (String, UInt64, String) -> Void)?

    public init(schedule: @escaping @Sendable (@escaping @Sendable () -> Void) -> Void = { DispatchQueue.main.async(execute: $0) }) {
        relay = Relay(schedule: schedule)
        relay.bridge = self
    }

    public var listener: Listener { relay }

    public func on(_ model: ModelId, _ callback: @escaping @MainActor () -> Void) {
        callbacks[model, default: []].append(callback)
    }

    func on(_ models: [ModelId], _ callback: @escaping @MainActor () -> Void) {
        for model in models { on(model, callback) }
    }

    public func onClipboard(_ handler: @escaping @MainActor (String, UInt64, String) -> Void) {
        clipboardHandler = handler
    }

    fileprivate func clipboard(session: String, generation: UInt64, text: String) {
        clipboardHandler?(session, generation, text)
    }

    fileprivate func flush() {
        for model in relay.take() {
            for callback in callbacks[model] ?? [] { callback() }
        }
        Labels.shared.sync()
    }
}

final class Relay: Listener, @unchecked Sendable {
    private let pending = OSAllocatedUnfairLock(initialState: Set<ModelId>())
    private let schedule: @Sendable (@escaping @Sendable () -> Void) -> Void
    @MainActor weak var bridge: Bridge?

    init(schedule: @escaping @Sendable (@escaping @Sendable () -> Void) -> Void) {
        self.schedule = schedule
    }

    func changed(model: ModelId) {
        let first = pending.withLock { pending in
            defer { pending.insert(model) }
            return pending.isEmpty
        }
        if first { schedule { MainActor.assumeIsolated { self.bridge?.flush() } } }
    }

    func clipboard(session: String, generation: UInt64, text: String) {
        schedule { MainActor.assumeIsolated { self.bridge?.clipboard(session: session, generation: generation, text: text) } }
    }

    fileprivate func take() -> Set<ModelId> {
        pending.withLock { pending in
            defer { pending = [] }
            return pending
        }
    }
}
