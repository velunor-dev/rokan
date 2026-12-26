// One session's terminal surface. A frame is borrowed for one tick. Commit row images, accessibility text, grid
// and drawnGeneration together only after every dirty row renders. Compare row generations against the last
// commit, overriding them on local invalidation or regrid. Use the same bitmap-compatible space for rows and colors.
// The performance probe measures start through transaction flush only for a newly committed generation.
//
// Coalesce resizes before frame acquisition and send cell dimensions in device pixels. On a new session generation,
// clear the waker before releasing its handle, discard held keys and composition, then resize before registering
// again to avoid a redundant wake. Reject queued wakes from older registrations. A title change alone does not
// replace the terminal. Detaching preserves the last images, whereas close permanently stops the view.
//
// Route input through send to enforce app lock and probe for closure even before the close wake arrives. Only
// keys, committed text and paste use share. Sessions owns the recipient set and returns retained peer handles.
// Release held keys before reporting focus loss. Focus requires both first responder and a key window.
// See TerminalView+Input and TerminalView+TextInput for event routing and composition.
import AppKit
import Combine
import RokanCore
import RokanKit
import rokan_appFFI

private final class Quiet: NSObject, CALayerDelegate, Sendable {
    static let shared = Quiet()

    func action(for layer: CALayer, forKey event: String) -> (any CAAction)? {
        NSNull()
    }
}

public struct FramePhases: Sendable {
    public var start, acquired, laidOut, rasterized, committed: TimeInterval

    public init(start: TimeInterval, acquired: TimeInterval, laidOut: TimeInterval, rasterized: TimeInterval, committed: TimeInterval) {
        (self.start, self.acquired, self.laidOut, self.rasterized, self.committed) = (start, acquired, laidOut, rasterized, committed)
    }
}

@MainActor public protocol TerminalAttachments: AnyObject {
    func accepts(_ pasteboard: NSPasteboard, session: String) -> Bool
    func take(_ pasteboard: NSPasteboard, into view: TerminalView, pasted: Bool) -> Bool
}

@MainActor public final class TerminalView: NSView {
    struct Resize: Equatable {
        let cols: UInt16
        let rows: UInt16
        let cellWidth: UInt16
        let cellHeight: UInt16
    }

    private static let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
    private static let blinkPeriod: TimeInterval = 0.6

    public let sessionID: String
    public private(set) var generation: UInt64
    public private(set) var drawnGeneration: UInt64 = 0
    public private(set) var grid: (cols: UInt16, rows: UInt16) = (0, 0)
    public var onContextMenu: (@MainActor (NSPoint) -> Void)?
    public var onFocus: (@MainActor () -> Void)?
    public var onGrid: (@MainActor () -> Void)?
    public var onCopy: @MainActor @Sendable (Bool) -> Void = { _ in }
    public var onDrawn: (@MainActor (FramePhases) -> Void)?
    public var attachments: (any TerminalAttachments)?
    public var typed: UInt64 { term { rokan_term_typed($0) } ?? 0 }
    private var phases = FramePhases(start: 0, acquired: 0, laidOut: 0, rasterized: 0, committed: 0)
    let registry: ShortcutRegistry
    private(set) var pump: FramePump!
    private var motionObserver: AnyCancellable?
    private(set) var handle: TerminalHandle?
    private(set) var waker: Waker?
    public private(set) var font: TerminalFont
    public private(set) var padding: CGFloat
    private(set) var rowLayers: [CALayer] = []
    private(set) var calls = 0
    private(set) var probes = 0
    private(set) var releases = 0
    private(set) var closes = 0
    private(set) var lastResize: Resize?
    private var pendingResize: Resize?
    let cursorLayer = CALayer()
    let markedLayer = CATextLayer()
    public var reduceMotion: () -> Bool = { false }
    public var inputLocked: () -> Bool = { false }
    lazy var pasteboard: NSPasteboard = .general
    lazy var textInputHandler: @MainActor (NSEvent) -> Void = { [unowned self] in interpretKeyEvents([$0]) }
    var marked = ""
    var markedSelection = NSRange(location: 0, length: 0)
    var keyEvent: NSEvent?
    var keyComposing = false
    var pressedKeys: [UInt16: NSEvent] = [:]
    var focusReported = false
    var wheelLines: CGFloat = 0
    var pointerSelects: Bool?
    var linkPress: (cell: Cell, generation: UInt64, cols: Int, rows: Int, origin: NSPoint)?
    public private(set) var cursorCell = (col: 0, row: 0)
    private let sessions: Sessions
    let settings: SettingsStore
    private let rowsLayer = CALayer()
    private var title: String
    var colorSpace = TerminalView.srgb
    private var colors: ColorCache
    private var layouter: RowLayouter
    private var texts: [String] = []
    private(set) var drawnCols = 0
    private var invalid = true
    private var cursorDirty = true
    private var cursorBlinks = false
    private var offline = false
    private var blinkStart: TimeInterval = 0
    private var registration: UInt64 = 0
    private var closed = false

    public init(sessions: Sessions, session: SessionView, settings: SettingsStore, registry: ShortcutRegistry) {
        TerminalFonts.register()
        self.sessions = sessions
        self.settings = settings
        self.registry = registry
        reduceMotion = { [settings] in
            effectiveMotion(preference: settings.snapshot.reduceMotion, system: NSWorkspace.shared.accessibilityDisplayShouldReduceMotion)
        }
        sessionID = session.id
        generation = session.generation
        title = session.title
        font = TerminalFont(
            family: settings.snapshot.terminalFont, size: CGFloat(settings.snapshot.terminalFontSize),
            scale: NSScreen.main?.backingScaleFactor ?? 1
        )
        padding = settings.theme.spacing(1)
        colors = ColorCache(colorSpace: Self.srgb)
        layouter = RowLayouter(font: font, colors: colors, theme: settings.theme)
        handle = TerminalHandle(sessions: sessions, session: session.id)
        super.init(frame: .zero)
        pump = FramePump(view: self) { [weak self] now in self?.tick(now: now) }
        updateConnection(session)
        wantsLayer = true
        for sublayer in [rowsLayer, cursorLayer, markedLayer] {
            sublayer.delegate = Quiet.shared
            layer!.addSublayer(sublayer)
        }
        markedLayer.isHidden = true
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.mouseMoved, .activeInKeyWindow, .inVisibleRect], owner: self))
        registerForDraggedTypes([.fileURL])
        setAccessibilityRole(.textArea)
        setAccessibilityIdentifier("terminal-\(sessionID)")
        registerWaker()
        observeSettings()
    }

    required init?(coder: NSCoder) {
        nil
    }

    isolated deinit {
        close()
    }

    override public var acceptsFirstResponder: Bool {
        true
    }

    override public func becomeFirstResponder() -> Bool {
        cursorChanged()
        focus(window?.isKeyWindow == true)
        onFocus?()
        return true
    }

    override public func resignFirstResponder() -> Bool {
        cursorChanged()
        focus(false)
        return true
    }

    override public func isAccessibilityElement() -> Bool {
        true
    }

    override public func accessibilityLabel() -> String? {
        title
    }

    override public func accessibilityValue() -> Any? {
        texts.joined(separator: "\n")
    }

    override public func setFrameSize(_ newSize: NSSize) {
        super.setFrameSize(newSize)
        guard !closed else { return }
        layoutRows()
        regrid()
        cursorChanged()
        caretMoved()
    }

    override public func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        let center = NotificationCenter.default
        center.removeObserver(self)
        guard !closed else { return }
        if let window {
            center.addObserver(self, selector: #selector(environmentChanged), name: NSWindow.didChangeScreenNotification, object: window)
            center.addObserver(self, selector: #selector(environmentChanged), name: NSScreen.colorSpaceDidChangeNotification, object: nil)
            motionObserver = MotionPolicy.observe(window) { [weak self] policy in
                self?.pump.motion = policy
                if policy == .hidden { self?.cursorLayer.opacity = 1 }
            }
            center.addObserver(self, selector: #selector(focusChanged(_:)), name: NSWindow.didBecomeKeyNotification, object: window)
            center.addObserver(self, selector: #selector(focusChanged(_:)), name: NSWindow.didResignKeyNotification, object: window)
            rebuild()
        } else {
            motionObserver = nil
            pump.motion = .hidden
            cursorLayer.opacity = 1
        }
    }

    override public func viewDidChangeBackingProperties() {
        super.viewDidChangeBackingProperties()
        guard !closed else { return }
        rebuild()
    }

    public func rebind(_ session: SessionView) {
        guard !closed else { return }
        title = session.title
        updateConnection(session)
        guard session.generation != generation else { return }
        clearWaker()
        releaseHandle()
        generation = session.generation
        handle = TerminalHandle(sessions: sessions, session: sessionID)
        pressedKeys.removeAll()
        linkPress = nil
        inputContext?.discardMarkedText()
        unmarkText()
        drawnGeneration = 0
        lastResize = nil
        regrid()
        sendResize()
        registerWaker()
        invalidate()
    }

    public func close() {
        guard !closed else { return }
        closes += 1
        closed = true
        NotificationCenter.default.removeObserver(self)
        motionObserver = nil
        pump.invalidate()
        clearWaker()
        releaseHandle()
    }

    public func search(_ pattern: String) -> Bool {
        var pattern = pattern
        guard let valid = term({ raw in pattern.withUTF8 { rokan_term_search(raw, $0.baseAddress, $0.count) } }) else { return false }
        pump.resume()
        return valid
    }

    public func searchNext(forward: Bool) -> Bool {
        guard let found = term({ rokan_term_search_next($0, forward) }) else { return false }
        pump.resume()
        return found
    }

    public func jumpPrompt(forward: Bool) {
        guard term({ rokan_term_jump_prompt($0, forward) }) == true else { return }
        pump.resume()
    }

    public var searchPosition: (index: Int, total: Int)? {
        guard let position = term({ rokan_term_search_position($0) }), position.total > 0 else { return nil }
        return (position.index, position.total)
    }

    public func searchClear() {
        guard term({ rokan_term_search_clear($0) }) != nil else { return }
        pump.resume()
    }

    func wake(_ registration: UInt64) {
        guard waker?.registration == registration, live() else { return }
        pump.resume()
    }

    @discardableResult func term<R>(_ body: (OpaquePointer) -> R) -> R? {
        guard let handle else { return nil }
        calls += 1
        return body(handle.raw)
    }

    @discardableResult func send<R>(_ body: (OpaquePointer) -> R) -> R? {
        guard !inputLocked(), live() else { return nil }
        return term(body)
    }

    @discardableResult func share<R>(_ body: (OpaquePointer) -> R) -> R? {
        guard let result = send(body) else { return nil }
        for target in sessions.syncHandles(session: sessionID).compactMap(TerminalHandle.init(retained:)) {
            _ = body(target.raw)
        }
        return result
    }

    private func live() -> Bool {
        guard let handle else { return false }
        probes += 1
        guard rokan_term_is_closed(handle.raw) else { return true }
        detach()
        return false
    }

    private func registerWaker() {
        registration &+= 1
        let registration = registration
        waker = handle.map { Waker.register(on: $0.raw, registration: registration) { [weak self] in self?.wake($0) } }
    }

    private func clearWaker() {
        guard let waker, let handle else { return }
        waker.clear(on: handle.raw)
        self.waker = nil
    }

    private func detach() {
        clearWaker()
        releaseHandle()
    }

    private func releaseHandle() {
        guard handle != nil else { return }
        handle = nil
        releases += 1
    }

    private func observeSettings() {
        withObservationTracking {
            _ = settings.snapshot
            _ = settings.theme
        } onChange: { [weak self] in
            Task { @MainActor in self?.settingsChanged() }
        }
    }

    private func settingsChanged() {
        guard !closed else { return }
        observeSettings()
        rebuild()
    }

    @objc private func environmentChanged(_ notification: Notification) {
        rebuild()
    }

    @objc private func focusChanged(_ notification: Notification) {
        cursorChanged()
        focus(window?.firstResponder === self && notification.name == NSWindow.didBecomeKeyNotification)
    }

    private func focus(_ focused: Bool) {
        guard focused != focusReported else { return }
        focusReported = focused
        if !focused { releaseKeys() }
        send { rokan_term_focus($0, focused) }
    }

    private func cursorChanged() {
        guard !closed else { return }
        cursorDirty = true
        pump.resume()
    }

    private func invalidate() {
        invalid = true
        pump.resume()
    }

    private func rebuild() {
        let snapshot = settings.snapshot
        let scale = window?.backingScaleFactor ?? font.scale
        colorSpace = RowRenderer.space(for: window?.screen?.colorSpace?.cgColorSpace)
        font = TerminalFont(family: snapshot.terminalFont, size: CGFloat(snapshot.terminalFontSize), scale: scale)
        padding = settings.theme.spacing(1)
        colors = ColorCache(colorSpace: colorSpace)
        layouter = RowLayouter(font: font, colors: colors, theme: settings.theme)
        for sublayer in rowLayers + [cursorLayer, markedLayer] {
            sublayer.contentsScale = scale
        }
        layoutRows()
        regrid()
        invalidate()
        caretMoved()
    }

    private func regrid() {
        var fit = RokanTermSize()
        guard rokan_term_fit(bounds.width, bounds.height, padding, font.scale, font.cellWidth, font.cellHeight, &fit) else { return }
        if grid != (fit.cols, fit.rows) {
            grid = (fit.cols, fit.rows)
            onGrid?()
        }
        let size = Resize(cols: fit.cols, rows: fit.rows, cellWidth: fit.cell_width, cellHeight: fit.cell_height)
        pendingResize = size == lastResize ? nil : size
        guard pendingResize != nil else { return }
        pump.resume()
    }

    private func sendResize() {
        guard let size = pendingResize else { return }
        pendingResize = nil
        if term({ rokan_term_resize($0, size.cols, size.rows, size.cellWidth, size.cellHeight) }) != nil {
            lastResize = size
        }
    }

    private func pixels(_ points: CGFloat) -> Int {
        Int((points * font.scale).rounded())
    }

    func cellRect(col: Int, row: Int, span: Int) -> CGRect {
        CGRect(
            x: padding + CGFloat(col) * font.cellWidth, y: bounds.height - padding - CGFloat(row + 1) * font.cellHeight,
            width: CGFloat(span) * font.cellWidth, height: font.cellHeight
        )
    }

    private func layoutRows() {
        rowsLayer.frame = bounds
        for (row, rowLayer) in rowLayers.enumerated() {
            rowLayer.frame = cellRect(col: 0, row: row, span: drawnCols)
        }
    }

    private func syncRows(_ count: Int) {
        while rowLayers.count > count {
            rowLayers.removeLast().removeFromSuperlayer()
        }
        while rowLayers.count < count {
            let rowLayer = CALayer()
            rowLayer.delegate = Quiet.shared
            rowLayer.contentsScale = font.scale
            rowsLayer.addSublayer(rowLayer)
            rowLayers.append(rowLayer)
        }
        texts = Array(repeating: "", count: count)
        layoutRows()
    }

    private func tick(now: TimeInterval) -> Bool? {
        guard let handle else { return nil }
        mark(\.start)
        sendResize()
        let generation = drawnGeneration
        calls += 1
        guard let drew = handle.withFrame({ draw($0, now: now) }) else {
            detach()
            return nil
        }
        blink(now: now)
        if drew, drawnGeneration != generation, let onDrawn {
            CATransaction.flush()
            mark(\.committed)
            onDrawn(phases)
        }
        return drew
    }

    private func mark(_ phase: WritableKeyPath<FramePhases, TimeInterval>) {
        if onDrawn != nil { phases[keyPath: phase] = CACurrentMediaTime() }
    }

    private func draw(_ f: UnsafePointer<RokanFrame>, now: TimeInterval) -> Bool {
        mark(\.acquired)
        let frame = f.pointee
        let (cols, rows) = (Int(frame.cols), Int(frame.rows))
        let regrid = cols != drawnCols || rows != rowLayers.count
        let all = invalid || regrid
        guard all || cursorDirty || frame.generation != drawnGeneration else { return false }
        let dirty = (0..<rows).filter { all || frame.row_generations[$0] > drawnGeneration }
        let layouts = dirty.map { layouter.layout(frame: f, row: $0) }
        mark(\.laidOut)
        guard let images = RowRenderer.render(
            layouts, width: pixels(CGFloat(cols) * font.cellWidth), height: pixels(font.cellHeight), colorSpace: colorSpace
        ) else { return false }
        mark(\.rasterized)
        if regrid {
            drawnCols = cols
            syncRows(rows)
        }
        for (index, row) in dirty.enumerated() {
            rowLayers[row].contents = images[index]
            texts[row] = layouts[index].text
        }
        layer?.backgroundColor = colors.color(frame.background)
        drawCursor(f)
        drawnGeneration = frame.generation
        invalid = false
        cursorDirty = false
        blinkStart = now
        return true
    }

    private func drawCursor(_ f: UnsafePointer<RokanFrame>) {
        let frame = f.pointee
        let cursor = frame.cursor
        cursorBlinks = cursor.blinking != 0
        if (Int(cursor.col), Int(cursor.row)) != cursorCell {
            cursorCell = (Int(cursor.col), Int(cursor.row))
            caretMoved()
        }
        cursorLayer.isHidden = Int(cursor.shape) == ROKAN_CURSOR_HIDDEN || cursor.col >= frame.cols || cursor.row >= frame.rows
        guard !cursorLayer.isHidden else { return }
        let cell = frame.cells[Int(cursor.row) * Int(frame.cols) + Int(cursor.col)]
        let span = cell.flags & ROKAN_CELL_WIDE != 0 ? 2 : 1
        let rect = cellRect(col: Int(cursor.col), row: Int(cursor.row), span: span)
        let color = colors.color(frame.cursor_color)
        let pixel = 1 / font.scale
        let bar = max(pixel, (font.cellWidth / 8 * font.scale).rounded() / font.scale)
        cursorLayer.contents = nil
        cursorLayer.backgroundColor = nil
        cursorLayer.borderWidth = 0
        switch Int(cursor.shape) {
        case _ where !focused, ROKAN_CURSOR_HOLLOW_BLOCK:
            cursorLayer.frame = rect
            cursorLayer.borderWidth = pixel
            cursorLayer.borderColor = color
        case ROKAN_CURSOR_BEAM:
            cursorLayer.frame = CGRect(x: rect.minX, y: rect.minY, width: bar, height: rect.height)
            cursorLayer.backgroundColor = color
        case ROKAN_CURSOR_UNDERLINE:
            cursorLayer.frame = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: bar)
            cursorLayer.backgroundColor = color
        default:
            cursorLayer.frame = rect
            cursorLayer.contents = block(f, row: Int(cursor.row), col: Int(cursor.col), span: span, color: color)
        }
    }

    private func block(_ f: UnsafePointer<RokanFrame>, row: Int, col: Int, span: Int, color: CGColor) -> CGImage? {
        let runs = layouter.layout(frame: f, row: row).runs(
            owning: col..<(col + span), shift: CGFloat(col) * font.cellWidth, color: colors.color(f.pointee.background)
        )
        let layout = RowLayout(text: "", scale: font.scale, background: color, fills: [], runs: runs, decorations: [])
        return RowRenderer.render(
            [layout], width: pixels(CGFloat(span) * font.cellWidth), height: pixels(font.cellHeight), colorSpace: colorSpace
        )?.first
    }

    private var focused: Bool {
        window?.firstResponder === self && window?.isKeyWindow == true
    }

    private func updateConnection(_ session: SessionView) {
        let dim: Bool
        switch (session.target, session.status) {
        case (.ssh, .disconnected), (.ssh, .reconnecting), (.ssh, .failed): dim = true
        default: dim = false
        }
        guard dim != offline else { return }
        offline = dim
        alphaValue = dim ? 0.55 : 1
        if dim {
            pump.blinking = false
            cursorLayer.opacity = 1
        } else {
            invalidate()
        }
    }

    private func blink(now: TimeInterval) {
        let blinks = !offline && cursorBlinks && !cursorLayer.isHidden && focused && !reduceMotion()
        pump.blinking = blinks
        cursorLayer.opacity = !blinks || Int((now - blinkStart) / Self.blinkPeriod) % 2 == 0 ? 1 : 0
    }
}
