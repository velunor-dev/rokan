// Size tabs to their titles and keep creation and navigation controls reachable during overflow.
// Include tab and pane position in spoken values for otherwise identical sessions.
import RokanCore
import RokanKit
import SwiftUI

struct TabBar: View {
    let store: SessionsStore
    @Environment(SettingsStore.self) private var settings

    static func closeMenu(_ ids: [String], tab: String, settings: SettingsStore, close: @escaping (String) -> Void) -> [MenuEntry] {
        guard let index = ids.firstIndex(of: tab) else { return [] }
        func entry(_ title: String, _ targets: [String], shortcut: String? = nil) -> MenuEntry {
            MenuEntry(title: L(title), icon: .x, shortcut: shortcut, enabled: !targets.isEmpty, identifier: title) {
                targets.forEach(close)
            }
        }
        return [
            entry("ui-close", [tab], shortcut: settings.shortcut(.closeTab).map(ShortcutsSection.keyLabel)), .separator,
            entry("ui-close-other-tabs", ids.filter { $0 != tab }),
            entry("ui-close-left-tabs", Array(ids[..<index])),
            entry("ui-close-right-tabs", Array(ids.dropFirst(index + 1))),
        ]
    }

    static func allSessions(_ snapshot: SessionsSnapshot) -> [Choice<String>] {
        snapshot.tabs.flatMap(\.leaves).compactMap { id in snapshot.sessions.first { $0.id == id } }.map { session in
            let local = session.target == .local
            let dot: DotStyle = switch session.status {
            case _ where local: .symbol(.terminalWindow, .textSecondary)
            case .disconnected: .hollow(.textTertiary)
            default: .session(session.dot)
            }
            return Choice(
                value: session.id, title: session.title, identifier: "all-sessions-\(session.id)", dot: dot,
                detail: local ? nil : session.name, spoken: [session.statusText, session.position].compactMap(\.self).joined(separator: ", "),
                icon: session.notice == nil ? nil : .bell, badge: session.panes.map(Int.init)
            )
        }
    }

    static func displaced(from old: CGRect, to new: CGRect, width: CGFloat) -> Bool {
        old.minX >= 0 && old.maxX <= width && (new.minX < 0 || new.maxX > width)
    }

    private func tabs(_ snapshot: SessionsSnapshot, proxy: ScrollViewProxy? = nil) -> some View {
        HStack(spacing: settings.theme.spacing(0)) {
            ForEach(snapshot.tabs, id: \.id) { tab in
                TabItem(tab: tab, active: tab.id == snapshot.active, store: store)
                .background {
                    if let proxy, tab.id == snapshot.active {
                        GeometryReader { geo in
                            Color.clear.onChange(of: geo.frame(in: .named("tab-strip"))) { old, new in
                                guard let view = geo.bounds(of: .named("tab-viewport")) else { return }
                                let offset = -view.minX - new.minX
                                if Self.displaced(from: old.offsetBy(dx: offset, dy: 0), to: new.offsetBy(dx: offset, dy: 0), width: view.width) {
                                    proxy.scrollTo(tab.id)
                                }
                            }
                        }
                    }
                }
                .id(tab.id)
            }
        }
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = store.snapshot
        let gap = theme.spacing(0)
        HStack(spacing: theme.spacing(2)) {
            HStack(alignment: .bottom, spacing: gap) {
                ViewThatFits(in: .horizontal) {
                    tabs(snapshot).fixedSize()
                    ScrollViewReader { proxy in
                        ScrollView(.horizontal, showsIndicators: false) {
                            tabs(snapshot, proxy: proxy).fixedSize().coordinateSpace(name: "tab-strip").background(TabWheel())
                        }
                            .coordinateSpace(name: "tab-viewport")
                            .mask {
                                HStack(spacing: 0) {
                                    LinearGradient(colors: [.clear, .black], startPoint: .leading, endPoint: .trailing)
                                        .frame(width: theme.spacing(2))
                                    Color.black
                                    LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                                        .frame(width: theme.spacing(2))
                                }
                            }
                            .onGeometryChange(for: CGFloat.self, of: { $0.size.width }) { _ in
                                if let active = snapshot.active { proxy.scrollTo(active) }
                            }
                            .onChange(of: snapshot.active, initial: true) { _, active in
                                if let active { proxy.scrollTo(active) }
                            }
                    }
                }
                IconButton(icon: .plus, color: .textSecondary, boxed: true, labelID: "ui-action-new-local-terminal", identifier: "tab-new") {
                    store.openLocal()
                }
                .frame(height: CGFloat(theme.metrics.h28))
            }
            .frame(minWidth: 0, maxWidth: .infinity, alignment: .bottomLeading)
            let all = Self.allSessions(snapshot)
            MenuButton(
                labelID: "ui-all-sessions", value: "\(all.count)", identifier: "all-sessions", choices: all,
                selected: store.focusedSession?.id ?? "", pick: { store.focus(session: $0) }
            ) { open in
                HStack(spacing: theme.spacing(1)) {
                    Image(icon: .listBullets).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                    Text(L("ui-all-sessions"))
                    Text("\(all.count)").foregroundStyle(theme.color(.textTertiary))
                }
                .modifier(ButtonFace(kind: .text, size: .compact, pressed: open))
            }
            .fixedSize()
            .frame(height: CGFloat(theme.metrics.h28))
        }
        .padding(.leading, theme.spacing(2))
        .padding(.trailing, theme.spacing(2) + theme.spacing(0))
        .frame(height: CGFloat(theme.metrics.h32), alignment: .bottom)
        .background(alignment: .bottom) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
        .background(theme.color(.panel))
        .contentShape(Rectangle())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("tab-bar")
    }
}

private struct TabItem: View {
    let tab: RokanCore.TabView
    let active: Bool
    let store: SessionsStore
    @Environment(SettingsStore.self) private var settings
    @ControlMotion private var motion
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        let panes = tab.leaves.count
        let value = [tab.statusText, tab.receiving ? L("ui-sync-tab") : nil].compactMap(\.self).joined(separator: ", ")
        HStack(spacing: theme.spacing(1)) {
            Button {
                store.selectTab(tab: tab.id)
            } label: {
                HStack(spacing: theme.spacing(1)) {
                    Group {
                        if let dot = tab.dot {
                            Dot(style: .session(dot))
                        } else {
                            Image(icon: .terminalWindow).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                        }
                    }
                    .frame(width: CGFloat(theme.metrics.iconSmall))
                    Text(tab.title)
                        .foregroundStyle(theme.color(active ? .textEmphasis : .textSecondary))
                        .lineLimit(1).truncationMode(.tail)
                        .fixedSize(horizontal: false, vertical: true)
                        .frame(maxWidth: .infinity, alignment: .leading)
                    if tab.receiving {
                        Image(icon: .arrowLineRight).glyph(theme.spacing(3))
                            .foregroundStyle(theme.color(.statusWarn))
                            .accessibilityHidden(true)
                    }
                    if panes > 1 {
                        Text("\(panes)").foregroundStyle(theme.color(.textTertiary))
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityIdentifier("tab-\(tab.id)")
            .accessibilityAddTraits(active ? .isSelected : [])
            .accessibilityValue(value)
            .accessibilityAction(named: Text(L("ui-close-tab"))) { store.closeTab(tab: tab.id) }
            .rokanTooltip(tab.help)
            IconButton(labelID: "ui-close-tab", identifier: "tab-close-\(tab.id)") {
                store.closeTab(tab: tab.id)
            }
            .opacity(active || hovering ? 1 : 0)
            .allowsHitTesting(active || hovering)
        }
        .font(Font(theme.font(.body)))
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h28))
        .frame(maxWidth: 192 * CGFloat(theme.metrics.scale))
        .rokanContextMenu(tab.title) {
            TabBar.closeMenu(store.snapshot.tabs.map(\.id), tab: tab.id, settings: settings, close: store.closeTab)
        }
        .background(SessionTabBackground(active: active, hovering: hovering))
        .animation(motion.hover, value: hovering)
        .onHover { hovering = $0 }
    }
}

private struct TabWheel: NSViewRepresentable {
    final class Wheel: NSView {
        private var monitor: Any?

        override func viewWillMove(toWindow window: NSWindow?) {
            super.viewWillMove(toWindow: window)
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] event in
                guard let self, event.window === self.window, let scroll = self.enclosingScrollView,
                      scroll.bounds.contains(scroll.convert(event.locationInWindow, from: nil)),
                      abs(event.scrollingDeltaY) > abs(event.scrollingDeltaX) else { return event }
                let clip = scroll.contentView
                let step = event.hasPreciseScrollingDeltas ? 1 : scroll.horizontalLineScroll
                var bounds = clip.bounds
                bounds.origin.x -= event.scrollingDeltaY * step
                clip.scroll(to: clip.constrainBoundsRect(bounds).origin)
                scroll.reflectScrolledClipView(clip)
                return nil
            }
        }
    }

    func makeNSView(context: Context) -> Wheel { Wheel() }
    func updateNSView(_ view: Wheel, context: Context) {}
}
