// Scrolls a place of the scrolled content into view whenever the key changes. Belongs behind that content.
import AppKit
import SwiftUI

struct ScrollReach<Key: Equatable>: NSViewRepresentable {
    let key: Key?
    let place: (NSView) -> CGRect?

    final class Reach: NSView {
        var key: Key?
        override var isFlipped: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }

    func makeNSView(context: Context) -> Reach { Reach() }

    func updateNSView(_ view: Reach, context: Context) {
        guard key != view.key else { return }
        view.key = key
        if key != nil, let place = place(view) { view.scrollToVisible(place) }
    }
}
