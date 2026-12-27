// Decides when a focus ring, or the outline of a text input, is drawn: after Tab, until a mouse button goes down. Arrow
// keys never bring it up. Each window keeps its own answer and starts without one, so a dialog opens with no ring and the
// window below has its ring back when the dialog closes. This never moves the focus.
// SwiftUI rings go through focusRing, and every hosting view takes focusRings for the ones the system draws. AppKit views
// that draw their own ask showsFocusRing. For the others the view with the focus has its focusRingType taken away until
// a ring is due.
// Tab in a text field moves the focus. In a terminal or text editor it is typing.
import AppKit
import Observation
import RokanTerminal
import SwiftUI

@MainActor @Observable final class FocusVisible {
    static let shared = FocusVisible()

    private(set) var shown = false
    @ObservationIgnored private let windows = NSHashTable<NSWindow>.weakObjects()
    @ObservationIgnored private weak var window: NSWindow? {
        didSet {
            guard window !== oldValue else { return }
            responder = window?.observe(\.firstResponder) { [weak self] _, _ in MainActor.assumeIsolated { self?.quietSystemRing() } }
        }
    }
    @ObservationIgnored private var responder: NSKeyValueObservation?
    @ObservationIgnored private weak var quiet: NSView?
    @ObservationIgnored private var quietType = NSFocusRingType.default

    private init() {
        NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]) { [weak self] event in
            self?.note(event)
            return event
        }
        NotificationCenter.default.addObserver(self, selector: #selector(becameKey), name: NSWindow.didBecomeKeyNotification, object: nil)
    }

    func note(_ event: NSEvent) {
        guard let window = event.window else { return }
        self.window = window
        if event.type != .keyDown {
            show(false, in: window)
        } else if Self.moves(event, from: window.firstResponder) {
            show(true, in: window)
        }
        update()
    }

    func shows(in window: NSWindow?) -> Bool {
        window.map(windows.contains) ?? false
    }

    @objc private func becameKey(_ note: Notification) {
        window = note.object as? NSWindow
        update()
    }

    private func show(_ shown: Bool, in window: NSWindow) {
        guard shown != windows.contains(window) else { return }
        if shown { windows.add(window) } else { windows.remove(window) }
        guard let view = window.firstResponder as? NSView else { return }
        view.noteFocusRingMaskChanged()
        (view as? NSTableView)?.enumerateAvailableRowViews { row, _ in row.needsDisplay = true }
    }

    private func update() {
        let shown = shows(in: window)
        if shown != self.shown { self.shown = shown }
        quietSystemRing()
    }

    private func quietSystemRing() {
        let focused = window?.firstResponder as? NSView
        if let quiet, shown || quiet !== focused {
            quiet.focusRingType = quietType
            self.quiet = nil
        }
        guard !shown, quiet == nil, let focused, !(focused is NSText), focused.focusRingType != .none else { return }
        (quiet, quietType) = (focused, focused.focusRingType)
        focused.focusRingType = .none
    }

    private static func moves(_ event: NSEvent, from responder: NSResponder?) -> Bool {
        guard event.specialKey == .tab || event.specialKey == .backTab,
              event.modifierFlags.isDisjoint(with: [.command, .control]), !(responder is TerminalView)
        else { return false }
        return (responder as? NSText)?.isFieldEditor ?? true
    }
}

extension NSView {
    var showsFocusRing: Bool {
        window?.firstResponder === self && FocusVisible.shared.shows(in: window)
    }
}

private struct FocusRings: ViewModifier {
    func body(content: Content) -> some View {
        content.focusEffectDisabled(!FocusVisible.shared.shown)
    }
}

public extension View {
    func focusRings() -> some View {
        modifier(FocusRings())
    }
}
