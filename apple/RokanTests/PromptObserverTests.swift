// Count registrations on a private center without presenting sheets.
@testable import Rokan
import AppKit
import SwiftUI
import Testing

@MainActor struct PromptObserverTests {
    private final class Center: NotificationCenter, @unchecked Sendable {
        var tokens: Set<ObjectIdentifier> = []

        override func addObserver(
            forName name: NSNotification.Name?, object obj: Any?, queue: OperationQueue?,
            using block: @escaping @Sendable (Notification) -> Void
        ) -> any NSObjectProtocol {
            let token = super.addObserver(forName: name, object: obj, queue: queue, using: block)
            tokens.insert(ObjectIdentifier(token))
            return token
        }

        override func removeObserver(_ observer: Any) {
            tokens.remove(ObjectIdentifier(observer as AnyObject))
            super.removeObserver(observer)
        }
    }

    @Test func releasingPresentersRemovesWindowObservers() {
        let window = NSWindow()
        let center = Center()
        var presenters = (0..<2).map { _ in
            PromptPresenter(window: window, center: center, hidden: { false }, pending: { false }, onClose: {}, content: { _ in AnyView(EmptyView()) })
        }
        #expect(center.tokens.count == 4)
        presenters.removeAll()
        #expect(center.tokens.isEmpty)
    }
}
