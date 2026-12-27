import AppKit
import RokanCore
import RokanKit

@MainActor public protocol StatusHost: AnyObject {
    var clicked: (() -> Void)? { get set }
    var appearance: NSAppearance { get }
    var onAppearanceChange: (() -> Void)? { get set }
    var onDismiss: (() -> Void)? { get set }
    func remove()
    func show(image: NSImage, label: String, title: String?, toolTip: String?, length: CGFloat)
    func present(_ content: NSView)
    func dismiss()
    var isPresented: Bool { get }
    var isVisible: Bool { get set }
}

@MainActor public struct TrayActions {
    let focus: (String) -> Void
    let raise: (AppPage?) -> Void
    let lock: () -> Void
    let quit: () -> Void
    let startForward: @MainActor (String) async -> Void
    let stopForward: (String) -> Void
    let busyQuitting: () -> Bool

    public init(focus: @escaping (String) -> Void, raise: @escaping (AppPage?) -> Void,
                lock: @escaping () -> Void, quit: @escaping () -> Void,
                startForward: @escaping @MainActor (String) async -> Void, stopForward: @escaping (String) -> Void,
                busyQuitting: @escaping () -> Bool) {
        self.focus = focus
        self.raise = raise
        self.lock = lock
        self.quit = quit
        self.startForward = startForward
        self.stopForward = stopForward
        self.busyQuitting = busyQuitting
    }
}
