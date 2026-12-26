// Panels can remain visible without being key. A frame-rate range is a hint on macOS,
// so also pace display-link callbacks and the presentation clock of throttled chart layers.
import AppKit
import Combine
import QuartzCore

package enum MotionPolicy {
    case hidden, unfocused, focused

    package static let backgroundRate = CAFrameRateRange(minimum: 1, maximum: 2, preferred: 2)
    package static let scrollRate = CAFrameRateRange(minimum: 15, maximum: 20, preferred: 20)
    package static let interval = 1 / Double(backgroundRate.maximum)

    package var range: CAFrameRateRange {
        self == .unfocused ? Self.backgroundRate : .default
    }

    package func chartRate(scrolling: Bool) -> CAFrameRateRange {
        self == .focused && scrolling ? Self.scrollRate : range
    }

    package init(visible: Bool, active: Bool, key: Bool, panel: Bool) {
        self = !visible ? .hidden : active && (key || panel) ? .focused : .unfocused
    }

    @MainActor package init(window: NSWindow) {
        self.init(visible: window.occlusionState.contains(.visible), active: NSApp.isActive,
                  key: window.isKeyWindow, panel: window is NSPanel)
    }

    @MainActor package static func observe(_ window: NSWindow, change: @escaping @MainActor (MotionPolicy) -> Void) -> AnyCancellable {
        let center = NotificationCenter.default
        let events = [
            center.publisher(for: NSApplication.didBecomeActiveNotification),
            center.publisher(for: NSApplication.didResignActiveNotification),
            center.publisher(for: NSWindow.didBecomeKeyNotification),
            center.publisher(for: NSWindow.didResignKeyNotification),
            center.publisher(for: NSWindow.didChangeOcclusionStateNotification)
        ]
        change(MotionPolicy(window: window))
        return Publishers.MergeMany(events).sink { [weak window] event in
            guard let window else { return }
            if let sender = event.object as? NSWindow, sender !== window { return }
            change(MotionPolicy(window: window))
        }
    }
}
