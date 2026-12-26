// Terminal workspace. Rebuild pane slots by tab ID while TerminalViewCache preserves the underlying views.
// Dismiss search on focus or generation changes because a reopened session can reuse an ID without its search.
// Synchronized input needs the command bar even when the normal bar preference is off.
import RokanKit
import SwiftUI

public struct TerminalPage: View {
    private let store: SessionsStore
    private let registry: ShortcutRegistry
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var model
    @Environment(TransfersStore.self) private var transfers
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale

    public init(store: SessionsStore, registry: ShortcutRegistry) {
        self.store = store
        self.registry = registry
    }

    public var body: some View {
        let theme = settings.theme
        let cache = window.terminals(store: store, transfers: transfers, model: model, registry: registry)
        Group {
            if store.snapshot.tabs.isEmpty {
                VStack(spacing: theme.spacing(1)) {
                    Text(L("ui-empty-terminal")).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityIdentifier("empty-terminal")
                    Text(L("ui-empty-terminal-hint")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    ActionButton("ui-local-terminal", icon: .terminalWindow, identifier: "empty-terminal-local", busy: false, error: nil) {
                        registry.perform(.newLocalTerminal)
                    }
                }
                .multilineTextAlignment(.center)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .accessibilityElement(children: .contain)
            } else {
                VStack(spacing: 0) {
                    TabBar(store: store)
                    if let tab = store.activeTab {
                        if window.search.isOpen, let session = store.focusedSession {
                            SearchBar(search: window.search, view: cache.view(for: session))
                            separator(theme)
                        }
                        PaneTree(store: store, tab: tab, cache: cache)
                            .id(tab.id)
                        if TerminalToolbar.selected(.commandBar, snapshot: store.snapshot, settings: settings.snapshot, pending: window.layoutStatus), store.focusedSession != nil {
                            separator(theme)
                            CommandBar(store: store)
                        }
                    } else {
                        Spacer(minLength: 0)
                    }
                }
            }
        }
        .onChange(of: store.snapshot.tabs, initial: true) {
            window.keepExpanded(store.snapshot.tabs)
        }
        .onChange(of: store.focusedSession?.id) {
            window.search.dismiss()
        }
        .onChange(of: store.focusedSession?.generation) {
            window.search.dismiss()
        }
        .onDisappear {
            window.search.dismiss()
        }
    }

    private func separator(_ theme: Theme) -> some View {
        Rectangle()
            .fill(theme.color(.separator))
            .frame(height: CGFloat(theme.metrics.separator) / displayScale)
    }
}
