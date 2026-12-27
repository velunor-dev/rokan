// NSMenu is only a source of bound AppKit actions. Never track it: all presentations use the window's dropdown host.
// Probe the secondary-click targets only during a context gesture. Ordinary hits must reach buttons and dock drags.
// Keep the source item alive until activation. File, process and transfer actions retain their targets through it.
// rokanMenu(isPresented:) is for a focus that lies outside of the view: Escape calls cancel, which has to return the
// focus.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

final class ActionItem: NSMenuItem {
    var danger = false
    var hint: String?
    private(set) var icon: Icon?
    private var run: (@MainActor () -> Void)?

    private init(title: String, icon: Icon?, action: Selector) {
        self.icon = icon
        super.init(title: title, action: action, keyEquivalent: "")
    }

    required init(coder: NSCoder) {
        super.init(coder: coder)
    }

    convenience init(_ title: String, icon: Icon, action: Selector) {
        self.init(title: title, icon: icon, action: action)
    }

    convenience init(_ title: String, icon: Icon, identifier: String, run: @escaping @MainActor () -> Void) {
        self.init(title: title, icon: icon, action: #selector(ActionItem.activate))
        bind(identifier, run)
    }

    convenience init(_ title: String, checked: Bool, identifier: String, run: @escaping @MainActor () -> Void) {
        self.init(title: title, icon: nil, action: #selector(ActionItem.activate))
        state = checked ? .on : .off
        bind(identifier, run)
    }

    private func bind(_ identifier: String, _ run: @escaping @MainActor () -> Void) {
        self.identifier = NSUserInterfaceItemIdentifier(identifier)
        self.run = run
        target = self
    }

    @MainActor @objc private func activate() { run?() }
}

struct MenuEntry {
    let title: String
    let icon: Icon?
    var image: NSImage?
    private(set) var isHeader = false
    let checked: Bool
    var shortcut: String?
    var enabled: Bool
    var danger: Bool
    var identifier: String
    var hint: String?
    var indent: Int
    var children: [MenuEntry]
    private(set) var keepsOpen = false
    private(set) var cutsMiddle = false
    let action: @MainActor () -> Void

    private init(title: String, icon: Icon?, checked: Bool, shortcut: String?, enabled: Bool, danger: Bool, identifier: String,
                 hint: String?, indent: Int, children: [MenuEntry], action: @escaping @MainActor () -> Void) {
        self.title = title
        self.icon = icon
        self.checked = checked
        self.shortcut = shortcut
        self.enabled = enabled
        self.danger = danger
        self.identifier = identifier
        self.hint = hint
        self.indent = indent
        self.children = children
        self.action = action
    }

    init(title: String, icon: Icon, image: NSImage? = nil, shortcut: String? = nil, enabled: Bool = true, danger: Bool = false, identifier: String = "",
         hint: String? = nil, children: [MenuEntry] = [], action: @escaping @MainActor () -> Void) {
        self.init(title: title, icon: icon, checked: false, shortcut: shortcut, enabled: enabled, danger: danger, identifier: identifier,
                  hint: hint, indent: 0, children: children, action: action)
        self.image = image
    }

    static func choice(title: String, checked: Bool, enabled: Bool = true, identifier: String = "", hint: String? = nil, keepsOpen: Bool = false,
                       cutsMiddle: Bool = false, action: @escaping @MainActor () -> Void) -> Self {
        var entry = Self(title: title, icon: nil, checked: checked, shortcut: nil, enabled: enabled, danger: false, identifier: identifier,
                         hint: hint, indent: 0, children: [], action: action)
        entry.keepsOpen = keepsOpen
        entry.cutsMiddle = cutsMiddle
        return entry
    }

    static func header(_ title: String) -> Self {
        var entry = Self(title: title, icon: nil, checked: false, shortcut: nil, enabled: false, danger: false, identifier: "", hint: nil,
             indent: 0, children: [], action: {})
        entry.isHeader = !title.isEmpty
        return entry
    }

    static var separator: Self { header("") }
    var divider: Bool { title.isEmpty && !enabled }
    var glyph: Icon? { checked ? .check : icon }

    static func grouped(_ items: [Self]) -> [Self] {
        var regular: [Self] = []
        var destructive: [Self] = []
        for item in items {
            if item.danger { destructive.append(item) }
            else if !item.divider || regular.last?.divider == false { regular.append(item) }
        }
        if regular.last?.divider == true { regular.removeLast() }
        if !regular.isEmpty && !destructive.isEmpty { regular.append(.separator) }
        return regular + destructive
    }

    @MainActor static func entries(_ menu: NSMenu) -> [Self] {
        menu.items.map { item in
            if item.isSeparatorItem { return .separator }
            let key = item.keyEquivalent
            let symbol: String = switch key {
            case "\r": "↩"
            case "\u{8}": "⌫"
            case "\u{f701}": "↓"
            default: key.uppercased()
            }
            let flags = item.keyEquivalentModifierMask
            let modifiers = (flags.contains(.control) ? "⌃" : "") + (flags.contains(.option) ? "⌥" : "")
                + (flags.contains(.shift) ? "⇧" : "") + (flags.contains(.command) ? "⌘" : "")
            let action = item as? ActionItem
            return Self(title: item.title, icon: action?.icon, checked: action?.icon == nil && item.state == .on,
                        shortcut: key.isEmpty ? nil : modifiers + symbol, enabled: item.isEnabled, danger: action?.danger == true,
                        identifier: item.identifier?.rawValue ?? "", hint: action?.hint, indent: item.indentationLevel,
                        children: item.submenu.map(entries) ?? []) {
                if let action = item.action, let target = item.target { NSApp.sendAction(action, to: target, from: item) }
            }
        }
    }
}

@resultBuilder enum MenuEntries {
    static func buildExpression(_ item: MenuEntry) -> [MenuEntry] { [item] }
    static func buildExpression(_ items: [MenuEntry]) -> [MenuEntry] { items }
    static func buildBlock(_ parts: [MenuEntry]...) -> [MenuEntry] { parts.flatMap { $0 } }
    static func buildArray(_ parts: [[MenuEntry]]) -> [MenuEntry] { parts.flatMap { $0 } }
    static func buildOptional(_ part: [MenuEntry]?) -> [MenuEntry] { part ?? [] }
    static func buildEither(first: [MenuEntry]) -> [MenuEntry] { first }
    static func buildEither(second: [MenuEntry]) -> [MenuEntry] { second }
}

struct ActionMenu {
    let title: String
    let entries: [MenuEntry]
}

struct RokanMenu<Label: View>: View {
    var title = L("ui-more")
    var indicator = false
    var opened: (Bool) -> Void = { _ in }
    @MenuEntries let items: () -> [MenuEntry]
    @ViewBuilder let label: () -> Label
    @State private var open = false
    @FocusState private var focused: Bool
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled

    var body: some View {
        Button { open.toggle() } label: {
            HStack(spacing: settings.theme.spacing(0)) {
                label()
                if indicator { Image(icon: .caretDown).glyph(CGFloat(settings.theme.metrics.iconSmall)).accessibilityHidden(true) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(interactions: .activate)
        .focused($focused)
        .onKeyPress(keys: [.downArrow, .return]) { _ in open = true; return .handled }
        .onChange(of: enabled) { if !enabled { open = false } }
        .onChange(of: open) { opened(open) }
        .anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
            guard open && enabled else { return nil }
            return .actions(anchor, title: title, entries: items()) { open = false } cancel: {
                open = false
                focused = true
            }
        }
    }
}

extension DropdownRequest {
    static func actions(_ anchor: Anchor<CGRect>, title: String, entries: [MenuEntry], point: CGPoint? = nil,
                        dismiss: @escaping @MainActor () -> Void, cancel: (@MainActor () -> Void)? = nil) -> Self {
        Self(anchor: anchor, choices: [], selected: "", panel: nil, close: { _ in (cancel ?? dismiss)() }, dismiss: dismiss,
             menu: ActionMenu(title: title, entries: MenuEntry.grouped(entries)), point: point)
    }
}

extension View {
    func rokanContextMenu(_ title: String, @MenuEntries items: @escaping () -> [MenuEntry]) -> some View {
        modifier(ContextAnchor(title: title, items: items))
    }

    func rokanMenu(_ title: String, isPresented: Binding<Bool>, cancel: @escaping @MainActor () -> Void,
                   @MenuEntries items: @escaping () -> [MenuEntry]) -> some View {
        overlay {
            Color.clear.allowsHitTesting(false).accessibilityHidden(true).anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
                guard isPresented.wrappedValue else { return nil }
                return .actions(anchor, title: title, entries: items()) { isPresented.wrappedValue = false } cancel: {
                    isPresented.wrappedValue = false
                    cancel()
                }
            }
        }
    }

    func onMenuKey(_ open: @escaping () -> Bool) -> some View {
        onKeyPress(keys: [KeyEquivalent("\u{f70d}"), KeyEquivalent("\u{f735}")]) { key in
            (key.key.character == "\u{f735}" || key.modifiers.contains(.shift)) && open() ? .handled : .ignored
        }
    }

    func rokanPopover(isPresented: Binding<Bool>, @ViewBuilder content: @escaping @MainActor () -> some View) -> some View {
        anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
            guard isPresented.wrappedValue else { return nil }
            return DropdownRequest(anchor: anchor, choices: [], selected: "", panel: nil,
                                   close: { _ in isPresented.wrappedValue = false }, dismiss: { isPresented.wrappedValue = false },
                                   popover: { AnyView(content()) })
        }
    }
}

private struct ContextAnchor: ViewModifier {
    let title: String
    let items: () -> [MenuEntry]
    @Environment(\.isEnabled) private var enabled
    @State private var point: CGPoint?

    func body(content: Content) -> some View {
        content
            .overlay {
                ContextClick { point = $0 }
                    .allowsHitTesting(enabled)
                    .accessibilityHidden(true)
                    .anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
                        guard let point, enabled else { return nil }
                        return .actions(anchor, title: title, entries: items(), point: point) { self.point = nil }
                    }
            }
            .onMenuKey {
                if enabled { point = .zero }
                return enabled
            }
            .accessibilityAction(.showMenu) { if enabled { point = .zero } }
    }
}

struct ContextClick: NSViewRepresentable {
    let open: (CGPoint) -> Void

    final class Click: NSView {
        static var probing = false
        var open: ((CGPoint) -> Void)?
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { Self.probing ? super.hitTest(point) : nil }

        static func find(at point: NSPoint, in root: NSView) -> Click? {
            probing = true
            defer { probing = false }
            return root.hitTest(root.superview?.convert(point, from: nil) ?? point) as? Click
        }

        func open(at point: NSPoint) { open?(convert(point, from: nil)) }
    }

    final class Gesture: NSGestureRecognizer, NSGestureRecognizerDelegate {
        private weak var trigger: Click?

        func gestureRecognizer(_ gestureRecognizer: NSGestureRecognizer, shouldAttemptToRecognizeWith event: NSEvent) -> Bool {
            guard event.type == .rightMouseDown || (event.type == .leftMouseDown && event.modifierFlags.contains(.control)) else { return false }
            trigger = view.flatMap { Click.find(at: event.locationInWindow, in: $0) }
            return trigger != nil
        }

        private func show(_ event: NSEvent) {
            guard let trigger else { return }
            state = .recognized
            trigger.open(at: event.locationInWindow)
        }

        override func rightMouseDown(with event: NSEvent) {
            super.rightMouseDown(with: event)
            show(event)
        }

        override func mouseDown(with event: NSEvent) {
            super.mouseDown(with: event)
            show(event)
        }
    }

    func makeNSView(context: Context) -> Click { Click() }
    func updateNSView(_ view: Click, context: Context) { view.open = open }
}

class MenuTableView: NSTableView {
    var rowEffects: (MotionTokens, Bool)?
    var actionMotion: Motion? {
        guard let window, let (tokens, reduced) = rowEffects else { return nil }
        return Motion(tokens: tokens, policy: MotionPolicy(window: window), reduceMotion: reduced)
    }

    var actionSource: NSMenu?
    var contextRow: Int { selectedRow }

    override func keyDown(with event: NSEvent) {
        let key = event.charactersIgnoringModifiers
        guard key == "\u{f735}" || (key == "\u{f70d}" && event.modifierFlags.contains(.shift)),
              contextRow >= 0, let window else { return super.keyDown(with: event) }
        let rect = rect(ofRow: contextRow)
        let point = convert(NSPoint(x: rect.midX, y: rect.midY), to: nil)
        if let click = NSEvent.mouseEvent(with: .rightMouseDown, location: point, modifierFlags: [], timestamp: event.timestamp,
                                         windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
            _ = menu(for: click)
        }
    }

    func contextItems(for event: NSEvent) -> NSMenu? {
        _ = super.menu(for: event)
        return actionSource
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        if let source = contextItems(for: event) {
            source.delegate?.menuNeedsUpdate?(source)
            showActions(MenuEntry.entries(source), title: source.title, at: event.locationInWindow)
        }
        return nil
    }
}

extension NSView {
    func showActions(_ menu: NSMenu) {
        showActions(MenuEntry.entries(menu), title: menu.title, at: convert(NSPoint(x: bounds.minX, y: isFlipped ? bounds.maxY : bounds.minY), to: nil))
    }

    func showActions(_ items: [MenuEntry], title: String, at point: CGPoint) {
        guard let window, !items.isEmpty else { return }
        NotificationCenter.default.post(name: MenuAnchor.request, object: window, userInfo: ["menu": ActionMenu(title: title, entries: items), "point": point])
    }
}

struct MenuAnchor: View {
    let place: DropdownPlace
    static let request = Notification.Name("RokanMenuRequest")
    @State private var current: (menu: ActionMenu, point: CGPoint)?

    var body: some View {
        Receiver(place: place) { current = ($0, $1) }
            .allowsHitTesting(false)
            .anchorPreference(key: DropdownKey.self, value: .bounds) { anchor in
                guard let current else { return nil }
                return .actions(anchor, title: current.menu.title, entries: current.menu.entries, point: current.point) { self.current = nil }
            }
    }

    private struct Receiver: NSViewRepresentable {
        let place: DropdownPlace
        let present: (ActionMenu, CGPoint) -> Void

        final class Listener: NSView {
            var present: ((ActionMenu, CGPoint) -> Void)?
            private let gesture = ContextClick.Gesture()

            override func viewWillMove(toWindow newWindow: NSWindow?) {
                gesture.view?.removeGestureRecognizer(gesture)
                super.viewWillMove(toWindow: newWindow)
            }

            override var isFlipped: Bool { true }

            override func viewDidMoveToWindow() {
                super.viewDidMoveToWindow()
                NotificationCenter.default.removeObserver(self, name: request, object: nil)
                if let window {
                    gesture.delegate = gesture
                    window.contentView?.addGestureRecognizer(gesture)
                    NotificationCenter.default.addObserver(self, selector: #selector(show), name: request, object: window)
                }
            }

            @objc private func show(_ note: Notification) {
                guard let menu = note.userInfo?["menu"] as? ActionMenu, let point = note.userInfo?["point"] as? CGPoint else { return }
                present?(menu, convert(point, from: nil))
            }
        }

        func makeNSView(context: Context) -> Listener {
            let view = Listener()
            place.view = view
            return view
        }

        func updateNSView(_ view: Listener, context: Context) { view.present = present }
    }
}
