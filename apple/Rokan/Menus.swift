// Builds the main menu and tracks open menus for lock cleanup. AppDelegate retains MenuTarget because
// NSMenuItem targets are weak. Bind each shortcut item to its action across registry changes and keep the
// hidden plus alias with whichever action owns equals.
// Recheck permissions on dispatch because key equivalents can bypass validation. A required restart disables
// all MenuTarget actions. Lock otherwise requires a password, and other actions require an unlocked app with
// no restore pending. Keep standard responder actions available to lock fields. Cancel tracking on lock so
// a menu opened beforehand cannot still act.
import AppKit
import RokanCore
import RokanKit

@MainActor final class MenuTarget: NSObject, NSMenuItemValidation {
    let registry: ShortcutRegistry
    private let model: AppModel
    private let documentInFront: @MainActor () -> Bool
    private static let shared: Set<ShortcutAction> = [.settings, .lock, .zoomIn, .zoomOut, .zoomReset]

    init(registry: ShortcutRegistry, model: AppModel, documentInFront: @escaping @MainActor () -> Bool = { false }) {
        self.registry = registry
        self.model = model
        self.documentInFront = documentInFront
    }

    private func allows(_ action: ShortcutAction) -> Bool {
        model.boot != .needsRestart && (Self.shared.contains(action) || !documentInFront())
            && (action == .lock ? model.lock.password : !model.lock.locked && !model.restorePending)
    }

    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        guard let action = item.representedObject as? ShortcutAction else { return true }
        return allows(action)
    }

    @objc func run(_ sender: NSMenuItem) {
        guard let action = sender.representedObject as? ShortcutAction, allows(action) else { return }
        registry.perform(action)
    }
}

@MainActor final class OpenMenus {
    private var menus: [NSMenu] = []
    private var tokens: [any NSObjectProtocol] = []

    init() {
        for name in [NSMenu.didBeginTrackingNotification, NSMenu.didEndTrackingNotification] {
            tokens.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { [weak self] note in
                nonisolated(unsafe) let menu = note.object as? NSMenu
                let began = note.name == NSMenu.didBeginTrackingNotification
                MainActor.assumeIsolated {
                    guard let self, let menu else { return }
                    if began { self.menus.append(menu) } else { self.menus.removeAll { $0 === menu } }
                }
            })
        }
    }

    isolated deinit {
        tokens.forEach(NotificationCenter.default.removeObserver)
    }

    func cancelAll() {
        for menu in menus.reversed() { menu.cancelTracking() }
    }
}

@MainActor enum Menus {
    static func build(registry: ShortcutRegistry, settings: SettingsStore, target: MenuTarget, updates: Updates) -> NSMenu {
        let handled = registry.handled(in: settings)
        let shortcut = { (entry: Shortcut) -> [NSMenuItem] in
            let make = { (key: String) -> NSMenuItem in
                let item = NSMenuItem(title: L(entry.action.labelID), action: #selector(MenuTarget.run(_:)), keyEquivalent: key)
                item.keyEquivalentModifierMask = entry.modifierFlags
                item.representedObject = entry.action
                item.target = target
                return item
            }
            guard let alias = entry.aliasKeyEquivalent else { return [make(entry.keyEquivalent)] }
            let hidden = make(alias)
            hidden.isHidden = true
            hidden.allowsKeyEquivalentWhenHidden = true
            return [make(entry.keyEquivalent), hidden]
        }
        let app: Set<ShortcutAction> = [.settings, .lock]
        let view = handled.filter { !app.contains($0.action) }.flatMap(shortcut)
        let window = submenu(L("ui-menu-window"), [
            item("ui-menu-minimize", #selector(NSWindow.performMiniaturize(_:)), "m"),
            item("ui-menu-zoom", #selector(NSWindow.performZoom(_:)), ""),
            .separator(),
            item("ui-menu-bring-all-to-front", #selector(NSApplication.arrangeInFront(_:)), ""),
        ])
        NSApp.windowsMenu = window.submenu
        let check = if case .ready(let version) = updates.state {
            NSMenuItem(title: L("ui-menu-install-update", ["version": version]), action: #selector(Updates.choose(_:)), keyEquivalent: "")
        } else {
            NSMenuItem(title: L("ui-menu-check-updates"), action: #selector(Updates.choose(_:)), keyEquivalent: "")
        }
        check.target = updates
        let main = NSMenu()
        main.items = [
            submenu("", [item("ui-menu-app-about", #selector(NSApplication.orderFrontStandardAboutPanel(_:)), ""), check, .separator()]
                + handled.filter { app.contains($0.action) }.flatMap(shortcut)
                + [
                    .separator(),
                    item("ui-menu-app-hide", #selector(NSApplication.hide(_:)), "h"),
                    item("ui-menu-app-hide-others", #selector(NSApplication.hideOtherApplications(_:)), "h", [.command, .option]),
                    item("ui-menu-app-show-all", #selector(NSApplication.unhideAllApplications(_:)), ""),
                    .separator(),
                    item("ui-menu-app-quit", #selector(NSApplication.terminate(_:)), "q"),
                ]),
            submenu(L("ui-menu-edit"), [
                item("ui-menu-undo", Selector(("undo:")), "z"),
                item("ui-menu-redo", Selector(("redo:")), "z", [.command, .shift]),
                .separator(),
                item("ui-menu-cut", #selector(NSText.cut(_:)), "x"),
                item("ui-menu-copy", #selector(NSText.copy(_:)), "c"),
                item("ui-menu-paste", #selector(NSText.paste(_:)), "v"),
                item("ui-menu-select-all", #selector(NSText.selectAll(_:)), "a"),
            ]),
            submenu(L("ui-menu-view"), view),
            window,
        ]
        return main
    }

    private static func item(
        _ titleID: String,
        _ action: Selector,
        _ key: String,
        _ modifiers: NSEvent.ModifierFlags = .command
    ) -> NSMenuItem {
        let item = NSMenuItem(title: L(titleID), action: action, keyEquivalent: key)
        item.keyEquivalentModifierMask = modifiers
        return item
    }

    private static func submenu(_ title: String, _ items: [NSMenuItem]) -> NSMenuItem {
        let menu = NSMenu(title: title)
        menu.items = items
        let item = NSMenuItem(title: title, action: nil, keyEquivalent: "")
        item.submenu = menu
        return item
    }
}
