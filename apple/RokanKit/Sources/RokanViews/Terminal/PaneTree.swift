// Active tab's pane tree. Split paths run from the root with 0 for first and 1 for second. Keep SplitterView's
// default range aligned with RATIO in sessions/mod.rs. Preview drags locally and commit the ratio on release.
//
// SwiftUI can update or dismantle an outgoing slot after another has adopted the cached terminal. Check ownership
// against the live tab and expansion state, never update order. Identity includes both path and whether the leaf
// stands alone because expansion preserves the path. A slot may detach only its own view. Only TerminalViewCache
// closes it. Preserve command-bar focus across pane moves regardless of mount order.
import AppKit
import RokanCore
import RokanKit
import RokanTerminal
import SwiftUI

struct PaneTree: View {
    let store: SessionsStore
    let tab: RokanCore.TabView
    let cache: TerminalViewCache
    @Environment(WindowState.self) private var window

    static func shown(_ tab: RokanCore.TabView, expanded: Bool) -> (pane: Pane, path: [UInt32]) {
        guard expanded, let path = TerminalHost.path(of: tab.focused, in: tab.layout) else { return (tab.layout, []) }
        return (.leaf(session: tab.focused), path)
    }

    var body: some View {
        let shown = Self.shown(tab, expanded: window.expanded.contains(tab.id))
        PaneNode(pane: shown.pane, path: shown.path, alone: true, tree: self)
    }
}

private struct PaneNode: View {
    let pane: Pane
    let path: [UInt32]
    let alone: Bool
    let tree: PaneTree

    var body: some View {
        switch pane {
        case .leaf(let session):
            PaneLeaf(id: session, path: path, alone: alone, tree: tree)
        case .split(let axis, let ratio, let first, let second):
            SplitNode(axis: axis, ratio: ratio, path: path, first: first, second: second, tree: tree)
        }
    }
}

private struct SplitNode: View {
    let axis: RokanCore.Axis
    let ratio: Float
    let path: [UInt32]
    let first: Pane
    let second: Pane
    let tree: PaneTree
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var dragged: Float?

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        let hit = theme.spacing(1)
        let horizontal = axis == .horizontal
        GeometryReader { proxy in
            let available = max((horizontal ? proxy.size.width : proxy.size.height) - line, 0)
            let lead = (available * CGFloat(dragged ?? ratio) * displayScale).rounded() / displayScale
            let offset = lead + line / 2 - hit / 2
            let stack = horizontal ? AnyLayout(HStackLayout(spacing: 0)) : AnyLayout(VStackLayout(spacing: 0))
            stack {
                PaneNode(pane: first, path: path + [0], alone: false, tree: tree)
                    .frame(width: horizontal ? lead : nil, height: horizontal ? nil : lead)
                Rectangle()
                    .fill(theme.color(.separator))
                    .frame(width: horizontal ? line : nil, height: horizontal ? nil : line)
                PaneNode(pane: second, path: path + [1], alone: false, tree: tree)
            }
            .overlay(alignment: .topLeading) {
                SplitHandle(
                    id: (["split"] + path.map(String.init)).joined(separator: "-"), axis: axis, ratio: dragged ?? ratio,
                    length: available
                ) { ratio, done in
                    if done {
                        tree.store.setRatio(tab: tree.tab.id, path: path, ratio: ratio)
                        dragged = nil
                    } else {
                        dragged = ratio
                    }
                }
                .frame(width: horizontal ? hit : nil, height: horizontal ? nil : hit)
                .offset(x: horizontal ? offset : 0, y: horizontal ? 0 : offset)
            }
        }
    }
}

private struct PaneLeaf: View {
    let id: String
    let path: [UInt32]
    let alone: Bool
    let tree: PaneTree
    @Environment(WindowState.self) private var window

    var body: some View {
        if let session = tree.store.snapshot.sessions.first(where: { $0.id == id }) {
            let focused = tree.tab.focused == id
            VStack(spacing: 0) {
                PaneHeader(session: session, tab: tree.tab, focused: focused, store: tree.store, cache: tree.cache)
                AuthBanner(session: session)
                KeepBanner(session: session, store: tree.store)
                SyncBanner(session: session, store: tree.store)
                DropBanner(session: session, drops: tree.cache.drops)
                TerminalHost(
                    view: tree.cache.view(for: session), focused: focused, path: path, alone: alone, tab: tree.tab.id, store: tree.store,
                    window: window
                )
                StatusBanner(session: session, store: tree.store).id(id)
            }
        }
    }
}

struct TerminalHost: NSViewRepresentable {
    let view: TerminalView
    let focused: Bool
    let path: [UInt32]
    let alone: Bool
    let tab: String
    let store: SessionsStore
    let window: WindowState

    static func path(of session: String, in pane: Pane) -> [UInt32]? {
        switch pane {
        case .leaf(let id): id == session ? [] : nil
        case .split(_, _, let first, let second):
            path(of: session, in: first).map { [0] + $0 } ?? path(of: session, in: second).map { [1] + $0 }
        }
    }

    static func holds(_ session: String, path: [UInt32], alone: Bool, in tab: RokanCore.TabView, expanded: Bool) -> Bool {
        let shown = PaneTree.shown(tab, expanded: expanded)
        guard let place = Self.path(of: session, in: shown.pane) else { return false }
        return shown.path + place == path && place.isEmpty == alone
    }

    func makeNSView(context: Context) -> TerminalSlot {
        TerminalSlot()
    }

    func updateNSView(_ slot: TerminalSlot, context: Context) {
        guard let live = store.snapshot.tabs.first(where: { $0.id == tab }),
            Self.holds(view.sessionID, path: path, alone: alone, in: live, expanded: window.expanded.contains(live.id))
        else { return }
        slot.show(view, focused: focused)
    }

    static func dismantleNSView(_ slot: TerminalSlot, coordinator: ()) {
        slot.subviews.forEach { $0.removeFromSuperview() }
    }
}

final class TerminalSlot: NSView {
    private var focused = false

    func show(_ terminal: TerminalView, focused: Bool) {
        let adopted = terminal.superview !== self
        if adopted {
            subviews.forEach { $0.removeFromSuperview() }
            terminal.frame = bounds
            addSubview(terminal)
        }
        let claims = focused && (adopted || !self.focused)
        self.focused = focused
        if claims { claim() }
    }

    override func resizeSubviews(withOldSize oldSize: NSSize) {
        subviews.forEach { $0.frame = bounds }
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if focused { claim() }
    }

    private func claim() {
        guard let window, let terminal = subviews.first, window.firstResponder !== terminal,
            !CommandBar.holdsFocus(in: window)
        else { return }
        window.makeFirstResponder(terminal)
    }
}
