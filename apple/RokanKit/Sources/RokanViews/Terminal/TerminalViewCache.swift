// Window-owned terminal views survive tab switches and pane reshaping. Rebind by session generation and close
// only when pruning against a settled snapshot. SwiftUI teardown does not imply session closure. A closed view
// must never be handed out again.
//
// Install the app lock check and motion override before use. Avoid redundant focus writes when a view becomes
// first responder during a SwiftUI update.
import Observation
import RokanCore
import RokanKit
import RokanTerminal

@MainActor @Observable public final class TerminalViewCache {
    @ObservationIgnored private let store: SessionsStore
    @ObservationIgnored private let model: AppModel
    @ObservationIgnored let registry: ShortcutRegistry
    @ObservationIgnored private let reduceMotion: (() -> Bool)?
    @ObservationIgnored private let copied: @MainActor @Sendable (Bool) -> Void
    @ObservationIgnored private var views: [String: TerminalView] = [:]
    @ObservationIgnored let drops: TerminalDrops
    private(set) var grids: [String: (cols: UInt16, rows: UInt16)] = [:]

    public init(
        store: SessionsStore, transfers: TransfersStore, model: AppModel, registry: ShortcutRegistry,
        reduceMotion: (() -> Bool)? = nil, copied: @escaping @MainActor @Sendable (Bool) -> Void = { _ in }
    ) {
        self.store = store
        self.model = model
        self.registry = registry
        self.reduceMotion = reduceMotion
        self.copied = copied
        drops = TerminalDrops(sessions: store, transfers: transfers, model: model)
        observe()
    }

    var count: Int {
        views.count
    }

    public func view(for session: SessionView) -> TerminalView {
        if let view = views[session.id] {
            view.rebind(session)
            return view
        }
        let view = TerminalView(sessions: store.sessions, session: session, settings: model.settings, registry: registry)
        if let reduceMotion { view.reduceMotion = reduceMotion }
        view.inputLocked = { [model] in model.lock.locked }
        view.onContextMenu = { [weak view] point in
            view?.showActions([
                MenuEntry(title: L("ui-terminal-copy"), icon: .copy, shortcut: "⌘C") { [weak view] in view?.copy(nil) },
                MenuEntry(title: L("ui-terminal-paste"), icon: .clipboardText, shortcut: "⌘V") { [weak view] in view?.paste(nil) },
            ], title: L("ui-nav-terminal"), at: point)
        }
        view.onFocus = { [weak store] in
            guard let store, store.focusedSession?.id != session.id else { return }
            store.focus(session: session.id)
        }
        view.onGrid = { [weak self, weak view] in
            guard let self, let view else { return }
            grids[session.id] = view.grid
        }
        view.attachments = drops
        view.onCopy = copied
        views[session.id] = view
        return view
    }

    func cached(_ session: String) -> TerminalView? {
        views[session]
    }

    public func prune(keeping sessions: [SessionView]) {
        let kept = Set(sessions.map(\.id))
        for (id, view) in views where !kept.contains(id) {
            view.close()
            views[id] = nil
            grids[id] = nil
        }
        drops.prune(keeping: kept)
    }

    private func observe() {
        withObservationTracking {
            _ = store.snapshot
        } onChange: { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.observe()
                self.prune(keeping: self.store.snapshot.sessions)
            }
        }
    }
}
