// The windows of the built-in editor, one for each open document. A document that is opened again raises its window.
//
// A window takes its keys before the main menu does, whose actions of the same name belong to the main window.
// The first window has the size and place of the last one used, later ones are moved from the one before.
// A lock ends the dialogs of every window through ModalSheets. The window then shows neither text nor name and cannot be
// captured, and one with unsaved changes stays open, as nobody can be asked.
import AppKit
import RokanCore
import class RokanCore.Document
import RokanKit
import SwiftUI

@MainActor public final class DocumentWindows: DocumentPresenter {
    private static let frameName = "document"

    private let app: AppModel
    private let savesFrame: Bool
    private let order: @MainActor (NSWindow) -> Void
    private let unlock: @MainActor () -> Void
    public private(set) var windows: [DocumentWindow] = []

    public init(
        app: AppModel, documents: DocumentsStore, savesFrame: Bool, order: @escaping @MainActor (NSWindow) -> Void,
        unlock: @escaping @MainActor () -> Void
    ) {
        (self.app, self.savesFrame, self.order, self.unlock) = (app, savesFrame, order, unlock)
        documents.changed = { [weak self] in self?.windows.forEach { $0.model.refresh() } }
        app.onLock { [weak self] in self?.windows.forEach { $0.model.lock() } }
        app.onUnlock { [weak self] in self?.windows.forEach { $0.model.unlock() } }
    }

    public var inFront: Bool {
        guard let key = NSApp.keyWindow else { return false }
        return windows.contains { $0 === key || $0 === key.sheetParent }
    }

    public func show(_ document: Document, from source: DocumentSource) {
        if let window = windows.first(where: { $0.model.document === document || $0.model.document.id() == document.id() }) {
            if window.isMiniaturized { window.deminiaturize(nil) }
            return order(window)
        }
        let window = DocumentWindow(DocumentModel(document, from: source, isLocked: { [app] in app.lockedNow }), app: app, unlock: unlock)
        if let last = windows.last {
            window.setFrame(last.frame, display: false)
            window.setFrameTopLeftPoint(window.cascadeTopLeft(from: NSPoint(x: last.frame.minX, y: last.frame.maxY)))
        } else if !(savesFrame && window.setFrameUsingName(Self.frameName)) {
            window.center()
        }
        window.closed = { [weak self] window in
            guard let self else { return }
            if savesFrame { window.saveFrame(usingName: Self.frameName) }
            windows.removeAll { $0 === window }
        }
        windows.append(window)
        order(window)
    }
}

public final class DocumentWindow: NSWindow, NSWindowDelegate {
    private static let size = NSSize(width: 900, height: 640)
    private static let smallest = NSSize(width: 480, height: 280)

    let model: DocumentModel
    fileprivate(set) var closed: (DocumentWindow) -> Void = { _ in }
    private let app: AppModel
    private let state = WindowState()
    private var confirmer: (any Confirmer)!
    private var asking = false

    init(_ model: DocumentModel, app: AppModel, unlock: @escaping @MainActor () -> Void) {
        (self.model, self.app) = (model, app)
        let scale = CGFloat(app.settings.theme.metrics.scale)
        super.init(
            contentRect: NSRect(x: 0, y: 0, width: Self.size.width * scale, height: Self.size.height * scale),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView], backing: .buffered, defer: false
        )
        titlebarAppearsTransparent = true
        titleVisibility = .hidden
        tabbingMode = .disallowed
        isReleasedWhenClosed = false
        autorecalculatesKeyViewLoop = true
        contentMinSize = NSSize(width: Self.smallest.width * scale, height: Self.smallest.height * scale)
        confirmer = UnlockedConfirmer(model: app, presenter: DialogConfirmer(settings: app.settings) { [weak self] in self })
        state.watchMotion(of: self)
        let page = DocumentPage(model: model, app: app, unlock: unlock).modifier(MotionSetting())
            .environment(app.settings).environment(app).environment(state).environment(\.confirmer, confirmer)
        let hosting = NSHostingView(rootView: page.focusRings())
        hosting.sizingOptions = []
        hosting.safeAreaRegions = []
        contentView = hosting
        delegate = self
        observe()
    }

    private func observe() {
        withObservationTracking {
            let locked = app.lock.locked
            title = locked ? "Rokan" : model.state.name
            sharingType = locked ? .none : .readOnly
            backgroundColor = app.settings.theme.nsColor(.background)
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
    }

    public func windowDidUpdate(_ notification: Notification) {
        layoutTitleButtons(app.settings.theme, state)
    }

    public func windowDidResize(_ notification: Notification) {
        layoutTitleButtons(app.settings.theme, state)
    }

    public func windowShouldClose(_ sender: NSWindow) -> Bool {
        guard model.document.state().dirty else { return true }
        if !asking {
            asking = true
            Task {
                if await model.mayClose(asking: confirmer) { close() }
                asking = false
            }
        }
        return false
    }

    public func windowWillClose(_ notification: Notification) {
        model.close()
        closed(self)
    }

    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        run(event) || super.performKeyEquivalent(with: event)
    }

    private func run(_ event: NSEvent) -> Bool {
        guard event.type == .keyDown else { return false }
        let modifiers = event.modifierFlags.intersection([.command, .option, .shift, .control])
        switch (event.characters(byApplyingModifiers: .command)?.lowercased(), modifiers) {
        case ("w", .command): if windowShouldClose(self) { close() }
        case _ where app.lock.locked: return false
        case ("s", .command): Task { await model.save() }
        case ("f", .command): model.find.open(replacing: false)
        case ("f", [.command, .option]): model.find.open(replacing: true)
        case ("g", .command): Task { await model.find.next() }
        case ("g", [.command, .shift]): Task { await model.find.next(forward: false) }
        case ("l", .command): model.goingTo = model.state.status == .ready
        default: return false
        }
        return true
    }
}

extension NSWindow {
    public func layoutTitleButtons(_ theme: Theme, _ state: WindowState) {
        guard let close = standardWindowButton(.closeButton), let minimize = standardWindowButton(.miniaturizeButton),
              let zoom = standardWindowButton(.zoomButton), let bar = close.superview, let container = bar.superview else { return }
        let height = CGFloat(theme.metrics.h44)
        if !styleMask.contains(.fullScreen) {
            let frame = NSRect(x: container.frame.minX, y: self.frame.height - height, width: container.frame.width, height: height)
            if container.frame != frame { container.frame = frame }
            if bar.frame != container.bounds { bar.frame = container.bounds }
        }
        let target = bar.convert(NSPoint(x: theme.spacing(4), y: container.frame.midY), from: container.superview)
        let dx = target.x - close.frame.minX
        for button in [close, minimize, zoom] {
            let frame = button.frame
            let origin = NSPoint(x: frame.minX + dx, y: target.y - frame.height / 2)
            if origin != frame.origin { button.setFrameOrigin(origin) }
        }
        let inset = zoom.convert(zoom.bounds, to: nil).maxX + theme.spacing(3)
        if state.leadingInset != inset { state.leadingInset = inset }
    }
}
