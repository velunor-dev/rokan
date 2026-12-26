// Shortcut registry and AppKit mapping. Menus dispatch registered global actions, terminal views handle their
// own context and settings lists both in Rust's order. An empty key means unbound.
//
// Translate AppKit names, back-tab and modifiers before Rust normalizes the chord.
// Expose plus as a menu alias for equals.
import AppKit
import RokanCore

@MainActor public final class ShortcutRegistry {
    private var actions: [ShortcutAction: @MainActor () -> Void] = [:]

    private var listing: (bindings: [Shortcut], rows: [Shortcut])?

    public init() {}

    public func register(_ action: ShortcutAction, _ run: @escaping @MainActor () -> Void) {
        if actions.updateValue(run, forKey: action) == nil { listing = nil }
    }

    public func perform(_ action: ShortcutAction) {
        actions[action]?()
    }

    public func handled(in settings: SettingsStore) -> [Shortcut] {
        settings.listedShortcuts(registered: Array(actions.keys), globalOnly: true)
    }

    public func listed(in settings: SettingsStore) -> [Shortcut] {
        let bindings = settings.shortcuts
        if let listing, listing.bindings == bindings { return listing.rows }
        let rows = settings.listedShortcuts(registered: Array(actions.keys), globalOnly: false)
        listing = (bindings, rows)
        return rows
    }
}

extension Shortcut {
    private static let named: [(name: String, key: String)] = [
        ("Up", "\u{F700}"), ("Down", "\u{F701}"), ("Left", "\u{F702}"), ("Right", "\u{F703}"), ("Tab", "\t"), ("Return", "\r"),
        ("Space", " "), ("Home", "\u{F729}"), ("End", "\u{F72B}"), ("PageUp", "\u{F72C}"), ("PageDown", "\u{F72D}"),
    ] + (1...20).map { (name: "F\($0)", key: String(utf16CodeUnits: [unichar(0xF703 + $0)], count: 1)) }

    private static let flags: [(NSEvent.ModifierFlags, Modifier)] = [(.command, .primary), (.shift, .shift), (.option, .alt), (.control, .control)]

    public var keyEquivalent: String {
        Self.named.first { $0.name == key }?.key ?? key.lowercased()
    }

    public var aliasKeyEquivalent: String? {
        key == "=" ? "+" : nil
    }

    public var modifierFlags: NSEvent.ModifierFlags {
        NSEvent.ModifierFlags(Self.flags.filter { modifiers.contains($0.1) }.map(\.0))
    }

    public static func keys(of event: NSEvent) -> ShortcutKey {
        let typed = event.charactersIgnoringModifiers ?? ""
        let name = named.first { $0.key == typed }?.name ?? (typed == "\u{19}" ? "Tab" : nil)
        let modifiers = flags.compactMap { event.modifierFlags.contains($0.0) ? $0.1 : nil }
        return normalizeKey(key: name ?? typed, named: name != nil, modifiers: modifiers)
    }
}
