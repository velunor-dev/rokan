// AppKit to RokanKeyEvent for rokan_term.h and Rust's keyboard encoder. Check the event type before reading
// keyCode. Use function characters for F21–F35 and device-specific flag bits to distinguish modifier sides.
//
// Keep text distinct from key identity. Control uses charactersIgnoringModifiers for kitty key identity, while
// legacy text can be a control byte. Request no modifiers explicitly for the base key because AppKit's ignoring
// variant retains Shift. Option composition consumes ALT unless Meta requests the plain key with ALT. Named
// keys retain ALT. Only presses can repeat, even when a release reuses a stored repeat event.
// shortcut: meta does not tell the left Option from the right, split it when only one should act as Meta.
import AppKit
import Carbon.HIToolbox
import rokan_appFFI

public enum KeyEncoding {
    private static let named: [Int: Int] = [
        kVK_Return: ROKAN_KEY_ENTER, kVK_ANSI_KeypadEnter: ROKAN_KEY_ENTER, kVK_Tab: ROKAN_KEY_TAB,
        kVK_Delete: ROKAN_KEY_BACKSPACE, kVK_Escape: ROKAN_KEY_ESCAPE, kVK_ForwardDelete: ROKAN_KEY_DELETE,
        kVK_Home: ROKAN_KEY_HOME, kVK_End: ROKAN_KEY_END, kVK_PageUp: ROKAN_KEY_PAGE_UP, kVK_PageDown: ROKAN_KEY_PAGE_DOWN,
        kVK_Help: ROKAN_KEY_INSERT, kVK_LeftArrow: ROKAN_KEY_ARROW_LEFT, kVK_RightArrow: ROKAN_KEY_ARROW_RIGHT,
        kVK_UpArrow: ROKAN_KEY_ARROW_UP, kVK_DownArrow: ROKAN_KEY_ARROW_DOWN,
        kVK_F1: ROKAN_KEY_F1, kVK_F2: ROKAN_KEY_F2, kVK_F3: ROKAN_KEY_F3, kVK_F4: ROKAN_KEY_F4, kVK_F5: ROKAN_KEY_F5,
        kVK_F6: ROKAN_KEY_F6, kVK_F7: ROKAN_KEY_F7, kVK_F8: ROKAN_KEY_F8, kVK_F9: ROKAN_KEY_F9, kVK_F10: ROKAN_KEY_F10,
        kVK_F11: ROKAN_KEY_F11, kVK_F12: ROKAN_KEY_F12, kVK_F13: ROKAN_KEY_F13, kVK_F14: ROKAN_KEY_F14,
        kVK_F15: ROKAN_KEY_F15, kVK_F16: ROKAN_KEY_F16, kVK_F17: ROKAN_KEY_F17, kVK_F18: ROKAN_KEY_F18,
        kVK_F19: ROKAN_KEY_F19, kVK_F20: ROKAN_KEY_F20,
    ]
    private static let functions: [Int: Int] = [
        NSF21FunctionKey: ROKAN_KEY_F21, NSF22FunctionKey: ROKAN_KEY_F22, NSF23FunctionKey: ROKAN_KEY_F23,
        NSF24FunctionKey: ROKAN_KEY_F24, NSF25FunctionKey: ROKAN_KEY_F25, NSF26FunctionKey: ROKAN_KEY_F26,
        NSF27FunctionKey: ROKAN_KEY_F27, NSF28FunctionKey: ROKAN_KEY_F28, NSF29FunctionKey: ROKAN_KEY_F29,
        NSF30FunctionKey: ROKAN_KEY_F30, NSF31FunctionKey: ROKAN_KEY_F31, NSF32FunctionKey: ROKAN_KEY_F32,
        NSF33FunctionKey: ROKAN_KEY_F33, NSF34FunctionKey: ROKAN_KEY_F34, NSF35FunctionKey: ROKAN_KEY_F35,
    ]
    private static let texts: [Int: String] = [
        ROKAN_KEY_ENTER: "\r", ROKAN_KEY_TAB: "\t", ROKAN_KEY_BACKSPACE: "\u{8}", ROKAN_KEY_ESCAPE: "\u{1b}",
    ]
    private static let modifiers: [Int: (key: Int, location: Int, device: UInt)] = [
        kVK_Shift: (ROKAN_KEY_SHIFT, ROKAN_LOCATION_LEFT, 0x2), kVK_RightShift: (ROKAN_KEY_SHIFT, ROKAN_LOCATION_RIGHT, 0x4),
        kVK_Control: (ROKAN_KEY_CONTROL, ROKAN_LOCATION_LEFT, 0x1),
        kVK_RightControl: (ROKAN_KEY_CONTROL, ROKAN_LOCATION_RIGHT, 0x2000),
        kVK_Option: (ROKAN_KEY_ALT, ROKAN_LOCATION_LEFT, 0x20), kVK_RightOption: (ROKAN_KEY_ALT, ROKAN_LOCATION_RIGHT, 0x40),
        kVK_Command: (ROKAN_KEY_SUPER, ROKAN_LOCATION_LEFT, 0x8), kVK_RightCommand: (ROKAN_KEY_SUPER, ROKAN_LOCATION_RIGHT, 0x10),
    ]
    private static let keypad: Set<Int> = [
        kVK_ANSI_Keypad0, kVK_ANSI_Keypad1, kVK_ANSI_Keypad2, kVK_ANSI_Keypad3, kVK_ANSI_Keypad4, kVK_ANSI_Keypad5,
        kVK_ANSI_Keypad6, kVK_ANSI_Keypad7, kVK_ANSI_Keypad8, kVK_ANSI_Keypad9, kVK_ANSI_KeypadDecimal,
        kVK_ANSI_KeypadMultiply, kVK_ANSI_KeypadPlus, kVK_ANSI_KeypadClear, kVK_ANSI_KeypadDivide, kVK_ANSI_KeypadEnter,
        kVK_ANSI_KeypadMinus, kVK_ANSI_KeypadEquals,
    ]

    public static func withEvent<R>(
        _ event: NSEvent, state: UInt8, meta: Bool = false, _ body: (UnsafePointer<RokanKeyEvent>) -> R
    ) -> R? {
        guard [.keyDown, .keyUp, .flagsChanged].contains(event.type) else { return nil }
        let code = Int(event.keyCode)
        let flags = event.modifierFlags
        var mods = mods(flags)
        var location = keypad.contains(code) ? ROKAN_LOCATION_NUMPAD : ROKAN_LOCATION_STANDARD
        var key = 0
        var chars = ""
        var unmodified = ""
        var text: String?
        if event.type == .flagsChanged {
            guard let modifier = modifiers[code] else { return nil }
            key = modifier.key
            location = modifier.location
        } else if let named = namedKey(event) {
            key = named
            text = texts[named]
        } else {
            guard var characters = event.characters, let ignoring = event.charactersIgnoringModifiers else { return nil }
            if flags.contains(.option) {
                let plain = event.characters(byApplyingModifiers: flags.subtracting(.option))
                if meta, let plain {
                    characters = plain
                } else if characters != plain {
                    mods &= ~ROKAN_MOD_ALT
                }
            }
            chars = flags.contains(.control) ? ignoring : characters
            unmodified = event.characters(byApplyingModifiers: []) ?? ignoring
            text = characters
        }
        var textBytes = text ?? ""
        let repeated: UInt8 = state == ROKAN_STATE_PRESSED && event.type == .keyDown && event.isARepeat ? 1 : 0
        return chars.withUTF8 { c in
            unmodified.withUTF8 { u in
                textBytes.withUTF8 { t in
                    let encoded = RokanKeyEvent(
                        named_key: UInt32(key), chars: c.baseAddress, chars_len: c.count, chars_unmodified: u.baseAddress,
                        chars_unmodified_len: u.count, text: text == nil ? nil : t.baseAddress, text_len: text == nil ? 0 : t.count,
                        mods: mods, location: UInt8(location), state: state, repeat: repeated
                    )
                    return withUnsafePointer(to: encoded, body)
                }
            }
        }
    }

    static func isNamed(_ event: NSEvent) -> Bool {
        namedKey(event) != nil
    }

    static func modifierDown(_ event: NSEvent) -> Bool? {
        guard event.type == .flagsChanged else { return nil }
        return modifiers[Int(event.keyCode)].map { event.modifierFlags.rawValue & $0.device != 0 }
    }

    private static func namedKey(_ event: NSEvent) -> Int? {
        guard event.type == .keyDown || event.type == .keyUp else { return nil }
        return named[Int(event.keyCode)] ?? event.charactersIgnoringModifiers?.unicodeScalars.first.flatMap { functions[Int($0.value)] }
    }

    static func mods(_ flags: NSEvent.ModifierFlags) -> UInt32 {
        let bits: [(NSEvent.ModifierFlags, UInt32)] = [
            (.shift, ROKAN_MOD_SHIFT), (.control, ROKAN_MOD_CTRL), (.option, ROKAN_MOD_ALT), (.command, ROKAN_MOD_SUPER),
        ]
        return bits.reduce(0) { flags.contains($1.0) ? $0 | $1.1 : $0 }
    }
}
