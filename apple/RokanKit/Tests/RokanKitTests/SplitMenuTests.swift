import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor struct SplitMenuTests {
    private func leaf(_ id: String) -> Pane { .leaf(session: id) }

    private func split(_ axis: RokanCore.Axis, _ first: Pane, _ second: Pane) -> Pane {
        .split(axis: axis, ratio: 0.5, first: first, second: second)
    }

    @Test func splitAndMoveIconsMarkTheDestination() {
        let icons: [Icon] = [.squareHalfMirror, .squareHalf, .squareHalfBottomFlip, .squareHalfBottom]
        #expect(SplitItem.splits.map(\.icon) == icons)
        #expect(SplitItem.moves.map(\.icon) == icons)
    }

    @Test func theMenuListsTheDesignsItemsWithTheirShortcuts() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let settings = fixture.model.settings
        let choices = SplitItem.choices(expanded: false, alone: false, settings: settings)
        let items = ["left", "right", "up", "down", "move-left", "move-right", "move-up", "move-down", "expand", "new-tab", "duplicate", "close"]
        #expect(choices.map(\.identifier) == items.map { "split-menu-\($0)" })
        #expect(choices.map(\.title) == [
            "ui-split-left", "ui-split-right", "ui-split-up", "ui-split-down", "ui-pane-move-left", "ui-pane-move-right", "ui-pane-move-up", "ui-pane-move-down",
            "ui-expand-pane", "ui-pane-move-new-tab", "ui-duplicate-split", "ui-close-pane",
        ].map(L))
        #expect(choices.map(\.detail) == [nil, "⌘D", nil, "⇧⌘D", nil, nil, nil, nil, "⇧⌘↩", nil, nil, "⌘W"])
        #expect(choices.allSatisfy { $0.enabled })
        let alone = SplitItem.choices(expanded: false, alone: true, settings: settings)
        #expect(alone.filter { !$0.enabled }.map(\.identifier) == ["move-left", "move-right", "move-up", "move-down", "expand", "new-tab"].map { "split-menu-\($0)" })
        let expanded = SplitItem.choices(expanded: true, alone: true, settings: settings)
        #expect(expanded.filter { !$0.enabled }.count == 5)
        #expect(expanded[8].title == L("ui-restore-pane"))
        try await settings.setShortcut(.splitRight, key: "R", modifiers: [.primary, .alt])
        try await settings.setShortcut(.expandPane, key: "", modifiers: [])
        try await settings.setShortcut(.movePaneUp, key: "Up", modifiers: [.primary, .control])
        #expect(
            SplitItem.choices(expanded: false, alone: false, settings: settings).map(\.detail)
                == [nil, "⌥⌘R", nil, "⇧⌘D", nil, nil, "⌃⌘↑", nil, nil, nil, nil, "⌘W"]
        )
    }

    @Test func eachItemActsOnTheSessionItWasOpenedFor() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let window = WindowState()
        let a = store.openLocal()
        var ids = Set([a])
        let run = { (item: SplitItem) throws -> String in
            let tab = try #require(store.activeTab)
            SplitItem.run(item.identifier, session: a, tab: tab, store: store, window: window)
            let new = try #require(store.activeTab.map { Set($0.leaves).subtracting(ids) }?.first)
            ids.insert(new)
            #expect(store.activeTab?.focused == new)
            return new
        }
        let b = try run(.left)
        #expect(store.activeTab?.layout == split(.horizontal, leaf(b), leaf(a)))
        let c = try run(.up)
        #expect(store.activeTab?.layout == split(.horizontal, leaf(b), split(.vertical, leaf(c), leaf(a))))
        let d = try run(.right)
        let e = try run(.down)
        #expect(
            store.activeTab?.layout == split(.horizontal, leaf(b), split(.vertical, leaf(c), split(.horizontal, split(.vertical, leaf(a), leaf(e)), leaf(d))))
        )
        let f = try run(.duplicate)
        #expect(store.activeTab?.leaves.count == 6)
        let move = { (item: SplitItem) throws in
            SplitItem.run(item.identifier, session: a, tab: try #require(store.activeTab), store: store, window: window)
            #expect(store.activeTab?.focused == a)
        }
        try move(.moveDown)
        #expect(store.activeTab?.leaves.last == a)
        try move(.moveLeft)
        #expect(store.activeTab?.leaves.first == a)
        try move(.newTab)
        #expect(store.activeTab?.layout == leaf(a))
        #expect(store.snapshot.tabs.count == 2)
        #expect(store.snapshot.tabs[0].leaves.sorted() == [b, c, d, e, f].sorted())
        let tab = try #require(store.activeTab)
        SplitItem.run(SplitItem.close.identifier, session: a, tab: tab, store: store, window: window)
        #expect(store.snapshot.tabs.count == 1)
        #expect(store.snapshot.sessions.count == 5)
    }

    @Test func expandShowsThePaneAloneUntilRestored() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let store = SessionsStore(sessions: fixture.app.sessions(), bridge: fixture.bridge)
        let window = WindowState()
        let tab = { try #require(store.activeTab) }
        let single = store.openLocal()
        window.toggleExpanded(single, in: try tab(), store: store)
        #expect(window.expanded.isEmpty)
        let a = store.openLocal()
        let b = try #require(store.split(session: a, axis: .vertical))
        let layout = try tab().layout
        let expanded = { window.expanded.contains(try tab().id) }
        var shown = PaneTree.shown(try tab(), expanded: try expanded())
        #expect(shown.pane == layout && shown.path == [])
        SplitItem.run(SplitItem.expand.identifier, session: a, tab: try tab(), store: store, window: window)
        #expect(try expanded())
        #expect(try tab().focused == a)
        shown = PaneTree.shown(try tab(), expanded: try expanded())
        #expect(shown.pane == leaf(a) && shown.path == [0])
        store.focus(session: b)
        shown = PaneTree.shown(try tab(), expanded: try expanded())
        #expect(shown.pane == leaf(b) && shown.path == [1])
        SplitItem.run(SplitItem.expand.identifier, session: b, tab: try tab(), store: store, window: window)
        #expect(!(try expanded()))
        shown = PaneTree.shown(try tab(), expanded: try expanded())
        #expect(shown.pane == layout && shown.path == [])
        SplitItem.run(SplitItem.expand.identifier, session: b, tab: try tab(), store: store, window: window)
        SplitItem.run(SplitItem.down.identifier, session: b, tab: try tab(), store: store, window: window)
        #expect(!(try expanded()))
        #expect(try tab().leaves.count == 3)
    }

    @Test func onlyThePlaceShownHoldsTheTerminal() {
        let tab = RokanCore.TabView(id: "t", title: "", layout: split(.horizontal, leaf("a"), leaf("b")), focused: "a", leaves: ["a", "b"])
        #expect(TerminalHost.holds("a", path: [0], alone: false, in: tab, expanded: false))
        #expect(!TerminalHost.holds("a", path: [0], alone: true, in: tab, expanded: false))
        #expect(TerminalHost.holds("a", path: [0], alone: true, in: tab, expanded: true))
        #expect(!TerminalHost.holds("a", path: [0], alone: false, in: tab, expanded: true))
        #expect(!TerminalHost.holds("b", path: [1], alone: false, in: tab, expanded: true))
        #expect(TerminalHost.holds("b", path: [1], alone: false, in: tab, expanded: false))
        let single = RokanCore.TabView(id: "s", title: "", layout: leaf("c"), focused: "c", leaves: ["c"])
        #expect(TerminalHost.holds("c", path: [], alone: true, in: single, expanded: false))
        #expect(!TerminalHost.holds("c", path: [0], alone: false, in: single, expanded: false))
    }
}
