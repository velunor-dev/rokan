// A sheet is a window of its own and often lower than the menu or calendar that opens in it. What has no room beside its
// button there opens in a transparent child panel over the main window's content, which has the room. The panel becomes
// key, so its content hears the keyboard, and gives that back to the sheet when it closes; losing it otherwise dismisses
// the content. A field of the sheet ends its editing, as it does when the content opens in the sheet itself.
// Setting ignoresMouseEvents keeps clicks beside the content from falling through the clear pixels.
// The way is chosen when the content opens, so a sheet that grows under an open menu does not start it anew. A popover
// is measured only once it shows, so in a sheet it always gets the panel. The content is handed the settings and the
// window state and nothing else: the whole environment of the sheet would keep the focus in the sheet.
import AppKit
import RokanKit
import SwiftUI

@MainActor final class DropdownPlace {
    weak var view: NSView?
    var inSheet: Bool { view?.window?.sheetParent != nil }
}

extension DropdownRequest {
    @MainActor func height(_ theme: Theme) -> CGFloat {
        guard popover == nil, panel == nil else { return .infinity }
        return CGFloat(menu?.entries.count ?? min(choices.count, 12)) * CGFloat(theme.metrics.h28) + 2 * theme.spacing(0)
    }
}

struct DropdownPresenter: View {
    let request: DropdownRequest
    let button: CGRect
    let bounds: CGSize
    @State private var outside: Bool

    init(request: DropdownRequest, button: CGRect, bounds: CGSize, outside: Bool) {
        (self.request, self.button, self.bounds) = (request, button, bounds)
        _outside = State(initialValue: outside)
    }

    var body: some View {
        if outside {
            DropdownWindow(request: request, button: button)
        } else {
            DropdownLayer(request: request, button: button, bounds: bounds)
        }
    }
}

private struct DropdownWindow: NSViewRepresentable {
    let request: DropdownRequest
    let button: CGRect
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window: WindowState?

    func makeNSView(context: Context) -> Anchor { Anchor() }

    func updateNSView(_ view: Anchor, context: Context) {
        view.button = button
        view.content = {
            AnyView(DropdownLayer(request: request, button: $0, bounds: $1).modifier(MotionSetting()).focusRings().environment(settings).environment(window))
        }
        view.place()
    }

    static func dismantleNSView(_ view: Anchor, coordinator: ()) { view.close() }

    final class Anchor: NSView {
        var button = CGRect.zero
        var content: ((CGRect, CGSize) -> AnyView)?
        private let panel = Panel()

        override var isFlipped: Bool { true }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return close() }
            window.addChildWindow(panel, ordered: .above)
            NotificationCenter.default.addObserver(self, selector: #selector(place), name: NSWindow.didResizeNotification, object: window)
            place()
            window.makeFirstResponder(nil)
            panel.makeKey()
        }

        @objc func place() {
            guard let content, var main = window else { return }
            let button = main.convertToScreen(convert(button, to: nil))
            while let parent = main.sheetParent { main = parent }
            let frame = main.contentRect(forFrameRect: main.frame)
            panel.setFrame(frame, display: false)
            panel.hosting.rootView = content(
                CGRect(x: button.minX - frame.minX, y: frame.maxY - button.maxY, width: button.width, height: button.height), frame.size
            )
        }

        func close() {
            guard let sheet = panel.parent else { return }
            NotificationCenter.default.removeObserver(self)
            let key = panel.isKeyWindow
            panel.contentView = nil
            sheet.removeChildWindow(panel)
            panel.orderOut(nil)
            if key { sheet.makeKey() }
        }
    }

    final class Panel: NSPanel {
        let hosting = NSHostingView(rootView: AnyView(EmptyView()))

        init() {
            super.init(contentRect: .zero, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
            isOpaque = false
            backgroundColor = .clear
            hasShadow = false
            hidesOnDeactivate = false
            ignoresMouseEvents = false
            isReleasedWhenClosed = false
            hosting.sizingOptions = []
            contentView = hosting
        }

        override var canBecomeKey: Bool { true }
    }
}
