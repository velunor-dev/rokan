// In-process accessibility helpers for package and app-hosted tests.
// Enable AXEnhancedUserInterface to expose SwiftUI's tree. Balance each hold because parallel scenes overlap.
// Only the last release may restore the state found on first use. Some AppKit elements expose attributes
// only through the legacy API. AX frames are in screen coordinates. A menu without room in its sheet has a child window,
// which counts as part of the sheet.
import AppKit

@MainActor enum AX {
    private static var holders = 0
    private static var found = false

    static func enable(_ on: Bool) {
        if on {
            if holders == 0 { found = enhanced }
            holders += 1
            enhance(true)
        } else {
            holders = max(holders - 1, 0)
            if holders == 0 { enhance(found) }
        }
    }

    static var enhanced: Bool {
        let read = NSSelectorFromString("accessibilityAttributeValue:")
        return (NSApplication.shared.perform(read, with: "AXEnhancedUserInterface")?.takeUnretainedValue() as? NSNumber)?.boolValue == true
    }

    private static func enhance(_ on: Bool) {
        let set = NSSelectorFromString("accessibilitySetValue:forAttribute:")
        _ = NSApplication.shared.perform(set, with: NSNumber(value: on), with: "AXEnhancedUserInterface")
    }

    static func get(_ element: NSObject, _ key: String, legacy: String? = nil) -> Any? {
        if element.responds(to: NSSelectorFromString(key)) { return element.value(forKey: key) }
        let old = NSSelectorFromString("accessibilityAttributeValue:")
        guard let legacy, element.responds(to: old) else { return nil }
        return element.perform(old, with: legacy)?.takeUnretainedValue()
    }

    static func children(_ element: NSObject) -> [NSObject] {
        let inside = (get(element, "accessibilityChildren", legacy: "AXChildren") as? [Any])?.compactMap { $0 as? NSObject } ?? []
        return inside + ((element as? NSWindow)?.childWindows ?? [])
    }

    static func identifier(_ element: NSObject) -> String? {
        get(element, "accessibilityIdentifier", legacy: "AXIdentifier") as? String
    }

    static func value(_ element: NSObject) -> String {
        get(element, "accessibilityValue", legacy: "AXValue").map { "\($0)" } ?? ""
    }

    static func name(_ element: NSObject) -> String {
        let label = get(element, "accessibilityLabel", legacy: "AXDescription") as? String ?? ""
        return label.isEmpty ? get(element, "accessibilityTitle", legacy: "AXTitle") as? String ?? "" : label
    }

    static func enabled(_ element: NSObject) -> Bool {
        (get(element, "isAccessibilityEnabled", legacy: "AXEnabled") as? NSNumber)?.boolValue == true
    }

    static func selected(_ element: NSObject) -> Bool {
        (get(element, "isAccessibilitySelected", legacy: "AXSelected") as? NSNumber)?.boolValue == true
    }

    static func frame(_ element: NSObject) -> NSRect {
        (get(element, "accessibilityFrame") as? NSValue)?.rectValue ?? .zero
    }

    static func frame(_ id: String, in window: NSWindow?) -> NSRect? {
        find(id, in: window).map(frame)
    }

    static func all(in root: NSObject?) -> [NSObject] {
        var found: [NSObject] = []
        var stack = [root].compactMap { $0 }
        while let element = stack.popLast() {
            found.append(element)
            stack += children(element)
        }
        return found
    }

    static func texts(in window: NSWindow) -> [String] {
        all(in: window).flatMap { [name($0), value($0)] }
    }

    static func elements(_ id: String, in window: NSWindow?) -> [NSObject] {
        all(in: window).filter { identifier($0) == id }
    }

    static func find(_ id: String, in window: NSWindow?) -> NSObject? {
        elements(id, in: window).first
    }

    static func press(_ element: NSObject) {
        _ = element.perform(NSSelectorFromString("accessibilityPerformPress"))
    }

    static func perform(_ name: String, on element: NSObject) -> Bool {
        let actions = get(element, "accessibilityCustomActions", legacy: "AXCustomActions") as? [NSAccessibilityCustomAction] ?? []
        guard let action = actions.first(where: { $0.name == name }) else { return false }
        if let handler = action.handler { return handler() }
        guard let target = action.target as? NSObject, let selector = action.selector else { return false }
        _ = target.perform(selector, with: action)
        return true
    }
}

@MainActor final class Box<Value> {
    var value: Value

    init(_ value: Value) {
        self.value = value
    }
}
