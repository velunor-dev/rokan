// PaneHeader already anchors the same session tooltip across the toolbar. Keep the More button's AX hint.
// Actions live in the pane heading. Only the focused pane offers window-wide actions.
// toggleCommandBar hides the bar giving first responder back to the focused terminal and turning Send to All off before
// it waits for the save, so the still-mounted field takes no Return meanwhile. endSession takes the session's ID and
// generation when pressed and hands them to SessionsStore.endSession, which ends exactly that session and generation
// wherever the focus has gone meanwhile.
import RokanCore
import RokanKit
import SwiftUI

struct TerminalToolbar: View {
    enum Item: Hashable {
        case duplicate, syncInput, find, commandBar, endSession
    }

    let store: SessionsStore
    let tab: RokanCore.TabView
    let registry: ShortcutRegistry
    let session: SessionView
    let focused: Bool
    let info: String
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer

    static func marksInterrupted(tab: RokanCore.TabView, session: SessionView) -> Bool {
        tab.leaves.count == 1 && session.interrupted
    }

    static func more(for session: SessionView) -> [Item] {
        session.keeping && session.status == .connected ? [.commandBar, .endSession] : [.commandBar]
    }

    static func enabled(_ item: Item, store: SessionsStore) -> Bool {
        item != .endSession || store.snapshot.ending == nil
    }

    static func failure(store: SessionsStore, session: SessionView?) -> String? {
        store.error ?? session?.endFailure
    }

    static func trailing(latency: String?, grid: (cols: UInt16, rows: UInt16)?) -> (latency: String?, size: String?) {
        (latency.flatMap { $0.isEmpty ? nil : $0 }, grid.map { "\($0.cols)×\($0.rows)" })
    }

    static func target(_ session: SessionView) -> String {
        "\(session.id) \(session.generation) \(session.epoch)"
    }

    static func keepHelp(_ session: SessionView, agent: MonitorAgent?) -> String {
        if session.keeping { return L("ui-session-kept-help") }
        return session.keepNotice.map { keepBanner(notice: $0, agent: agent).text } ?? L("ui-keep-off-help")
    }

    @discardableResult static func endSession(
        _ session: SessionView, store: SessionsStore, confirmer: any Confirmer
    ) -> Task<Void, Never> {
        let (id, generation) = (session.id, session.generation)
        return Task {
            await store.endSession(session: id, generation: generation) { wording in
                await confirmer.confirm(
                    Confirmation(
                        title: wording.title, message: wording.message, action: wording.action, cancel: L("ui-cancel"),
                        identifier: "session-end"
                    )
                )
            }
        }
    }

    static func label(_ item: Item) -> String {
        switch item {
        case .duplicate: "ui-duplicate-session"
        case .syncInput: "ui-action-sync-input"
        case .find: "ui-action-find"
        case .commandBar: "ui-action-command-bar"
        case .endSession: "ui-action-end-session"
        }
    }

    static func help(_ item: Item) -> String? {
        switch item {
        case .duplicate: L("ui-tip-duplicate-session")
        case .commandBar: L("ui-tip-command-bar")
        case .endSession: L("ui-tip-end-session")
        case .syncInput: L("ui-sync-input-help")
        case .find: nil
        }
    }

    static func identifier(_ item: Item) -> String {
        switch item {
        case .duplicate: "toolbar-duplicate"
        case .syncInput: "toolbar-sync-input"
        case .find: "toolbar-find"
        case .commandBar: "toolbar-command-bar"
        case .endSession: "toolbar-end-session"
        }
    }

    static func icon(_ item: Item) -> Icon {
        switch item {
        case .duplicate: .copySimple
        case .syncInput: .broadcast
        case .find: .magnifyingGlass
        case .commandBar: .cursorText
        case .endSession: .stopCircle
        }
    }

    static func selected(_ item: Item, snapshot: SessionsSnapshot, settings: SettingsSnapshot, pending: PickStatus? = nil) -> Bool {
        switch item {
        case .syncInput: snapshot.syncInput
        case .commandBar: snapshot.syncInput || (pending?.value(settings.commandBar) ?? settings.commandBar)
        default: false
        }
    }

    static func run(
        _ item: Item, store: SessionsStore, session: SessionView, registry: ShortcutRegistry, settings: SettingsStore,
        window: WindowState, confirmer: any Confirmer
    ) {
        switch item {
        case .duplicate: store.duplicate(session: session.id)
        case .syncInput:
            if store.snapshot.syncInput {
                store.setSyncTargets([:])
            } else {
                window.sheet = .syncInput
            }
        case .find: registry.perform(.find)
        case .commandBar: toggleCommandBar(store: store, settings: settings, window: window)
        case .endSession: endSession(session, store: store, confirmer: confirmer)
        }
    }

    @discardableResult static func toggleCommandBar(store: SessionsStore, settings: SettingsStore, window: WindowState) -> Task<Void, Never> {
        let shown = selected(.commandBar, snapshot: store.snapshot, settings: settings.snapshot, pending: window.layoutStatus)
        if shown {
            window.focusTerminal(store.focusedSession)
            store.setSyncTargets([:])
        }
        return window.setCommandBar(!shown, settings: settings)
    }

    var body: some View {
        ViewThatFits(in: .horizontal) {
            controls(compact: false)
            controls(compact: true)
        }
    }

    private func controls(compact: Bool) -> some View {
        HStack(spacing: settings.theme.spacing(0)) {
            if focused && !compact { button(.duplicate, session: session) }
            SplitMenu(session: session, tab: tab, store: store, identifier: tab.leaves.count == 1 ? "toolbar-split" : "pane-split-\(session.id)") { open in
                PaneGlyph(icon: .squareSplitHorizontal, open: open)
            }
            .rokanTooltip(L("ui-split"))
            if focused {
                if !compact {
                    button(.syncInput, session: session)
                    button(.find, session: session)
                }
                more(session, compact: compact)
            }
            if tab.leaves.count > 1 {
                IconButton(boxed: true, labelID: "ui-close-pane", identifier: "pane-close-\(session.id)") {
                    store.closeSession(session: session.id)
                }
            }
        }
        .fixedSize()
    }

    private func button(_ item: Item, session: SessionView) -> some View {
        let on = Self.selected(item, snapshot: store.snapshot, settings: settings.snapshot, pending: window.layoutStatus)
        return IconButton(
            icon: Self.icon(item), color: on ? .textEmphasis : .textSecondary, boxed: true, labelID: Self.label(item),
            identifier: Self.identifier(item)
        ) {
            run(item, session: session)
        }
        .background(RoundedRectangle(cornerRadius: CGFloat(settings.theme.metrics.radius)).fill(on ? settings.theme.color(.selectionNav) : .clear))
        .accessibilityAddTraits(on ? .isSelected : [])
        .disabled(!Self.enabled(item, store: store))
        .rokanTooltip(Self.help(item) ?? L(Self.label(item)))
    }

    private func more(_ session: SessionView, compact: Bool) -> some View {
        let items = (compact ? [Item.duplicate, .syncInput, .find] : []) + Self.more(for: session)
        return RokanMenu {
            for item in items {
                if item == .commandBar {
                    MenuEntry.choice(title: L(Self.label(item)),
                                     checked: Self.selected(item, snapshot: store.snapshot, settings: settings.snapshot, pending: window.layoutStatus),
                                     enabled: Self.enabled(item, store: store), identifier: Self.identifier(item), hint: Self.help(item)) {
                        run(item, session: session)
                    }
                } else {
                    MenuEntry(title: L(Self.label(item)), icon: Self.icon(item), enabled: Self.enabled(item, store: store),
                              identifier: Self.identifier(item), hint: Self.help(item)) {
                        run(item, session: session)
                    }
                }
            }
        } label: {
            Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall))
                .foregroundStyle(settings.theme.color(.textSecondary))
                .frame(width: CGFloat(settings.theme.metrics.h24), height: CGFloat(settings.theme.metrics.h24))
                .contentShape(Rectangle())
        }
        .id(Self.target(session))
        .accessibilityLabel(L("ui-more"))
        .accessibilityValue(info)
        .accessibilityIdentifier("toolbar-more")
        .accessibilityHint(Text(verbatim: info))
    }

    private func run(_ item: Item, session: SessionView) {
        Self.run(item, store: store, session: session, registry: registry, settings: settings, window: window, confirmer: confirmer)
    }
}
