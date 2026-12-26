// Session state and shared model-store conventions. Refresh after actions so callers can use the new snapshot
// before notifications arrive. Only synchronous main-actor operations can safely share a failure slot. Return
// async results to their originating controls and preserve Rust's structured error kinds for follow-up prompts.
import Observation
import RokanCore

public extension SessionView {
    var syncTarget: SyncTarget { SyncTarget(generation: generation, epoch: epoch) }
}

@MainActor protocol ModelStore: AnyObject {
    func refresh()
}

@MainActor protocol FailingStore: ModelStore {
    var error: String? { get set }
}

public struct StoreError: Error, Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case failed, exists, unapproved(group: String), forward(ForwardField)
    }

    public let message: String
    public var kind = Kind.failed
}

extension StoreError {
    init(_ error: any Error) {
        message = error.message
        switch error as? AppError {
        case .Exists: kind = .exists
        case .Unapproved(_, let group): kind = .unapproved(group: group)
        case .ForwardField(_, let field): kind = .forward(field)
        default: break
        }
    }
}

extension Result where Failure == StoreError {
    public var message: String? {
        if case .failure(let error) = self { error.message } else { nil }
    }
}

extension ModelStore {
    func subscribe(_ bridge: Bridge, _ models: [ModelId]) {
        bridge.on(models) { [weak self] in self?.refresh() }
    }

    func attempt<T>(_ action: () async throws -> T) async -> Result<T, StoreError> {
        defer { refresh() }
        do {
            return .success(try await action())
        } catch {
            return .failure(StoreError(error))
        }
    }

    func attempt<T>(_ action: () throws -> T) -> Result<T, StoreError> {
        defer { refresh() }
        do {
            return .success(try action())
        } catch {
            return .failure(StoreError(error))
        }
    }
}

extension FailingStore {
    @discardableResult func run<T>(_ action: () throws -> T) -> T? {
        if error != nil { error = nil }
        defer { refresh() }
        do {
            return try action()
        } catch {
            self.error = error.message
            return nil
        }
    }
}

extension Error {
    public var message: String {
        switch self as any Error {
        case let error as StoreError: error.message
        case AppError.Cloud(let message, _), AppError.Failed(let message), AppError.Exists(let message), AppError.AlternativeConfirm(let message),
             AppError.RevokeFirst(let message, _), AppError.Unapproved(let message, _), AppError.ForwardField(let message, _), ContainersError.Changed(let message), ContainersError.Failed(let message),
             RunError.Invalid(let message): message
        default: localizedDescription
        }
    }
}

@MainActor @Observable public final class SessionsStore: SnapshotStore<SessionsSnapshot>, SnapshotModel, FailingStore {
    public let sessions: Sessions
    public internal(set) var error: String?

    public init(sessions: Sessions, bridge: Bridge) {
        self.sessions = sessions
        super.init(bridge, .sessions, read: sessions.state)
    }

    public var activeTab: TabView? {
        snapshot.tabs.first { $0.id == snapshot.active }
    }

    public var focusedSession: SessionView? {
        snapshot.sessions.first { $0.id == snapshot.focused }
    }

    @discardableResult public func connect(connection: String) -> String {
        run { sessions.connect(connection: connection) }!
    }

    @discardableResult public func openLocal() -> String {
        run { sessions.openLocal() }!
    }

    @discardableResult public func duplicate(session: String) -> String? {
        run { try sessions.duplicate(session: session) }
    }

    @discardableResult public func split(session: String, axis: Axis, before: Bool = false) -> String? {
        run { try sessions.split(session: session, axis: axis, before: before) }
    }

    public func movePane(session: String, axis: Axis, before: Bool) {
        run { try sessions.movePane(session: session, axis: axis, before: before) }
    }

    public func moveToNewTab(session: String) {
        run { try sessions.moveToNewTab(session: session) }
    }

    public func expandPane(session: String) -> Bool {
        run { sessions.expandPane(session: session) } == true
    }

    public func focus(session: String) {
        run { sessions.focus(session: session) }
    }

    public func setRatio(tab: String, path: [UInt32], ratio: Float) {
        run { try sessions.setRatio(tab: tab, path: path, ratio: ratio) }
    }

    public func closeSession(session: String) {
        run { sessions.closeSession(session: session) }
    }

    public func closeTab(tab: String) {
        run { sessions.closeTab(tab: tab) }
    }

    public func selectTab(tab: String) {
        run { sessions.selectTab(tab: tab) }
    }

    public func nextTab() {
        run { sessions.nextTab() }
    }

    public func previousTab() {
        run { sessions.previousTab() }
    }

    @discardableResult public func reconnect(session: String) -> String? {
        if error != nil { error = nil }
        return attempt { try sessions.reconnect(session: session) }.message
    }

    @discardableResult public func setSyncTargets(_ targets: [String: SyncTarget]) -> Bool {
        run { sessions.setSyncTargets(targets: targets) } == true
    }

    public func setReceiving(session: SessionView, on: Bool) {
        run { sessions.setReceiving(session: session.id, target: session.syncTarget, on: on) }
    }

    public func dismissKeepNotice(session: String) {
        run { sessions.dismissKeepNotice(session: session) }
    }

    public func dismissAgentRefusal(session: String) {
        run { sessions.dismissAgentRefusal(session: session) }
    }

    public func endSession(session: String, generation: UInt64, confirm: (ConfirmText) async -> Bool) async {
        guard let wording = sessions.beginEnd(session: session, generation: generation) else { return }
        refresh()
        let confirmed = await confirm(wording)
        await sessions.finishEnd(session: session, generation: generation, confirmed: confirmed)
        refresh()
    }

    public func installAgent(session: String) async throws {
        try await sessions.installAgent(session: session)
    }

    @discardableResult public func resolveHostKey(session: String, issue: UInt64) async -> Result<Void, StoreError> {
        await attempt { try await sessions.resolveHostKey(session: session, issue: issue) }
    }
}
