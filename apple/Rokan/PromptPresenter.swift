// Presents a queue of authentication prompts or transfer conflicts above the current sheet stack.
// End the sheet on its original parent. During willClose that parent can still look attached, so exclude it
// when finding a new parent. QuitGate holds the stack fixed while its confirmation is on top.
// Building a sheet or revealing the app can change the queue, and raising synchronously updates both presenters.
// Guard against reentry, recheck pending before attachment and discard a prepared auth sheet if Rust's live
// front ID changes or disappears. Auth may raise a hidden window. Conflicts wait until it is shown again.
import AppKit
import Observation
import SwiftUI

@MainActor final class PromptPresenter {
    private let window: NSWindow
    private let center: NotificationCenter
    private var tokens: [any NSObjectProtocol] = []
    private let hidden: @MainActor () -> Bool
    private let pending: @MainActor () -> Bool
    private let liveFront: (@MainActor () -> UInt64?)?
    private var preparing = false
    private let reveal: (@MainActor () -> Void)?
    private let onClose: @MainActor () -> Void
    private let content: @MainActor (CGFloat) -> AnyView
    var makeSheet: @MainActor (AnyView) -> NSWindow = { NSWindow(contentViewController: NSHostingController(rootView: $0.focusRings())) }
    private(set) var sheet: NSWindow?
    private(set) var parent: NSWindow?
    var held = false {
        didSet { if !held { update() } }
    }

    init(
        window: NSWindow, center: NotificationCenter = .default, hidden: @escaping @MainActor () -> Bool, pending: @escaping @MainActor () -> Bool,
        liveFront: (@MainActor () -> UInt64?)? = nil, reveal: (@MainActor () -> Void)? = nil,
        onClose: @escaping @MainActor () -> Void, content: @escaping @MainActor (CGFloat) -> AnyView
    ) {
        self.window = window
        self.center = center
        self.hidden = hidden
        self.pending = pending
        self.liveFront = liveFront
        self.reveal = reveal
        self.onClose = onClose
        self.content = content
        for name in [NSWindow.didEndSheetNotification, NSWindow.willCloseNotification] {
            tokens.append(center.addObserver(forName: name, object: nil, queue: .main) { [weak self] note in
                let closing = note.name == NSWindow.willCloseNotification
                let closed = closing ? (note.object as AnyObject?).map(ObjectIdentifier.init) : nil
                MainActor.assumeIsolated { self?.changed(closed: closed) }
            })
        }
        observe()
    }

    isolated deinit {
        tokens.forEach(center.removeObserver)
    }

    private func changed(closed: ObjectIdentifier?) {
        if closed == ObjectIdentifier(window) {
            onClose()
        } else {
            update(closing: closed)
        }
    }

    private func observe() {
        withObservationTracking {
            _ = pending()
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
        update()
    }

    func update(closing: ObjectIdentifier? = nil) {
        guard !held, !preparing else { return }
        let wasPending = pending()
        if let sheet, let parent, hidden() || !wasPending || closing == ObjectIdentifier(parent) || gone(parent) {
            self.sheet = nil
            self.parent = nil
            parent.endSheet(sheet)
        }
        guard wasPending, sheet == nil, !hidden() || reveal != nil else { return }
        preparing = true
        defer { preparing = false }
        var prepared: (front: UInt64?, sheet: NSWindow)?
        func currentSheet() -> NSWindow? {
            while !held {
                let front = liveFront?()
                if liveFront != nil && front == nil { return nil }
                if let prepared, prepared.front == front { return prepared.sheet }
                prepared = (front, makeSheet(content(window.contentLayoutRect.height * 0.85)))
            }
            return nil
        }
        guard currentSheet() != nil else { return }
        if hidden() || window.isMiniaturized || NSApp.isHidden { reveal?() }
        var top = window
        while let next = top.attachedSheet, ObjectIdentifier(next) != closing { top = next }
        guard let sheet = currentSheet(), pending() else { return }
        self.sheet = sheet
        parent = top
        top.beginSheet(sheet)
    }

    private func gone(_ parent: NSWindow) -> Bool {
        parent !== window && (parent.sheetParent == nil || !parent.isVisible)
    }
}
