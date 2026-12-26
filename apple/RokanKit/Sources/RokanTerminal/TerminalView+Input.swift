// Terminal input routing. First-responder terminal shortcuts precede global menu bindings. During composition,
// pass keyDown to the input method even with Command. Pair keyUp with the first sent press so releasing modifiers
// cannot change key identity. A menu can consume Return and forward repeats to a newly focused terminal. Ignore
// those repeats unless this view sent the press.
//
// Only open a link for a completed click on the same drawn cell, generation, grid and origin. Never retry a stale
// frame against new content. Precise wheel deltas are points, other deltas are lines. Carry fractional lines.
// Offer paste to attachments before reading text and recheck drop acceptance at landing. Quick commands must count
// as typed input to invalidate pending path insertions. Share events before encoding so each peer uses its own mode.
// shortcut: the targets of a key are looked up at each event, so a terminal included or excluded while a key is held
// can see a release without its press or miss the release (visible only to programs that asked the kitty protocol for
// release events). Track each press's targets if a user reports a stuck key.
import AppKit
import Carbon.HIToolbox
import RokanCore
import RokanKit
import rokan_appFFI

extension TerminalView {
    typealias Cell = (col: UInt16, row: UInt16, side: UInt8)

    override public func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard window?.firstResponder === self else { return super.performKeyEquivalent(with: event) }
        let pressed = Shortcut.keys(of: event)
        guard !pressed.key.isEmpty, let entry = settings.shortcuts.first(where: {
            $0.context == .terminal && $0.key == pressed.key && $0.modifiers == pressed.modifiers
        }) else { return super.performKeyEquivalent(with: event) }
        registry.perform(entry.action)
        return true
    }

    override public func keyDown(with event: NSEvent) {
        let composing = hasMarkedText()
        if !composing {
            if event.isARepeat, pressedKeys[event.keyCode] == nil,
               event.keyCode == kVK_Return || event.keyCode == kVK_ANSI_KeypadEnter { return }
            guard !event.modifierFlags.contains(.command) else { return super.keyDown(with: event) }
            let flags = event.modifierFlags
            if flags.contains(.control) || KeyEncoding.isNamed(event) || (flags.contains(.option) && settings.snapshot.optionAsMeta) {
                return sendKey(event)
            }
        }
        keyEvent = event
        keyComposing = composing
        defer { keyEvent = nil }
        textInputHandler(event)
    }

    override public func keyUp(with event: NSEvent) {
        guard let press = pressedKeys.removeValue(forKey: event.keyCode) else { return }
        sendKey(press, state: UInt8(ROKAN_STATE_RELEASED))
    }

    override public func flagsChanged(with event: NSEvent) {
        guard let down = KeyEncoding.modifierDown(event) else { return super.flagsChanged(with: event) }
        if down {
            sendKey(event)
        } else if pressedKeys.removeValue(forKey: event.keyCode) != nil {
            sendKey(event, state: UInt8(ROKAN_STATE_RELEASED))
        }
    }

    override public func mouseDown(with event: NSEvent) {
        window?.makeFirstResponder(self)
        linkPress = nil
        if event.modifierFlags.contains(.command) {
            linkPress = drawnCell(at: event).map { ($0, drawnGeneration, drawnCols, rowLayers.count, convert(NSPoint.zero, to: nil)) }
            return
        }
        let cell = cell(at: event)
        let reported = mouse(event, button: ROKAN_BUTTON_LEFT, action: ROKAN_ACTION_PRESS, at: cell)
        pointerSelects = !reported
        guard !reported else { return }
        let kind = switch event.clickCount {
        case 2: ROKAN_SELECT_SEMANTIC
        case 3...: ROKAN_SELECT_LINES
        default: event.modifierFlags.contains(.option) ? ROKAN_SELECT_BLOCK : ROKAN_SELECT_SIMPLE
        }
        term { rokan_term_select_start($0, UInt8(kind), cell.col, cell.row, cell.side) }
        pump.resume()
    }

    override public func mouseDragged(with event: NSEvent) {
        linkPress = nil
        guard let selects = pointerSelects else { return }
        let cell = cell(at: event)
        mouse(event, button: ROKAN_BUTTON_LEFT, action: ROKAN_ACTION_MOVE, at: cell)
        guard selects else { return }
        term { rokan_term_select_update($0, cell.col, cell.row, cell.side) }
        pump.resume()
    }

    override public func mouseUp(with event: NSEvent) {
        if let press = linkPress {
            linkPress = nil
            guard let cell = drawnCell(at: event), cell.col == press.cell.col, cell.row == press.cell.row,
                  press.generation == drawnGeneration, press.cols == drawnCols, press.rows == rowLayers.count,
                  press.origin == convert(NSPoint.zero, to: nil)
            else { return }
            return openLink(at: cell)
        }
        guard pointerSelects != nil else { return }
        pointerSelects = nil
        mouse(event, button: ROKAN_BUTTON_LEFT, action: ROKAN_ACTION_RELEASE, at: cell(at: event))
    }

    override public func rightMouseDown(with event: NSEvent) {
        guard !mouse(event, button: ROKAN_BUTTON_RIGHT, action: ROKAN_ACTION_PRESS, at: cell(at: event)) else { return }
        if !inputLocked() { onContextMenu?(event.locationInWindow) }
    }

    override public func rightMouseDragged(with event: NSEvent) {
        mouse(event, button: ROKAN_BUTTON_RIGHT, action: ROKAN_ACTION_MOVE, at: cell(at: event))
    }

    override public func rightMouseUp(with event: NSEvent) {
        mouse(event, button: ROKAN_BUTTON_RIGHT, action: ROKAN_ACTION_RELEASE, at: cell(at: event))
    }

    override public func otherMouseDown(with event: NSEvent) {
        if !middleMouse(event, action: ROKAN_ACTION_PRESS) { super.otherMouseDown(with: event) }
    }

    override public func otherMouseDragged(with event: NSEvent) {
        if !middleMouse(event, action: ROKAN_ACTION_MOVE) { super.otherMouseDragged(with: event) }
    }

    override public func otherMouseUp(with event: NSEvent) {
        if !middleMouse(event, action: ROKAN_ACTION_RELEASE) { super.otherMouseUp(with: event) }
    }

    private func middleMouse(_ event: NSEvent, action: Int) -> Bool {
        event.buttonNumber == 2 && mouse(event, button: ROKAN_BUTTON_MIDDLE, action: action, at: cell(at: event))
    }

    override public func mouseMoved(with event: NSEvent) {
        mouse(event, button: ROKAN_BUTTON_NONE, action: ROKAN_ACTION_MOVE, at: cell(at: event))
    }

    override public func scrollWheel(with event: NSEvent) {
        wheelLines += event.hasPreciseScrollingDeltas ? event.scrollingDeltaY / font.cellHeight : event.scrollingDeltaY
        let lines = wheelLines.rounded(.towardZero)
        guard lines != 0 else { return }
        wheelLines -= lines
        let cell = cell(at: event)
        send { rokan_term_wheel($0, Int32(clamping: Int(lines)), cell.col, cell.row, KeyEncoding.mods(event.modifierFlags)) }
        pump.resume()
    }

    @objc public func copy(_ sender: Any?) {
        guard !inputLocked(), let text = term({ Self.take(rokan_term_selection_text($0)) }) ?? nil else { return }
        SystemPasteboard(name: pasteboard.name, report: onCopy).copy(text)
    }

    @objc public func paste(_ sender: Any?) {
        guard !inputLocked(), attachments?.take(pasteboard, into: self, pasted: true) != true,
              var text = pasteboard.string(forType: .string),
              share({ raw in text.withUTF8 { rokan_term_paste(raw, $0.baseAddress, $0.count) } }) != nil
        else { return }
        pump.resume()
    }

    @discardableResult public func insert(_ text: String, userInput: Bool = false) -> Bool {
        var text = text
        let write = userInput ? rokan_term_paste : rokan_term_insert
        guard send({ raw in text.withUTF8 { write(raw, $0.baseAddress, $0.count) } }) == true else { return false }
        pump.resume()
        return true
    }

    override public func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        !inputLocked() && attachments?.accepts(sender.draggingPasteboard, session: sessionID) == true ? .copy : []
    }

    override public func draggingUpdated(_ sender: any NSDraggingInfo) -> NSDragOperation {
        draggingEntered(sender)
    }

    override public func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        guard !inputLocked(), let attachments, attachments.accepts(sender.draggingPasteboard, session: sessionID) else { return false }
        window?.makeFirstResponder(self)
        return attachments.take(sender.draggingPasteboard, into: self, pasted: false)
    }

    func sendKey(_ event: NSEvent, state: UInt8 = UInt8(ROKAN_STATE_PRESSED)) {
        let meta = settings.snapshot.optionAsMeta
        guard (share({ raw in KeyEncoding.withEvent(event, state: state, meta: meta) { rokan_term_key(raw, $0) } }) ?? nil) != nil
        else { return }
        if state == ROKAN_STATE_PRESSED, pressedKeys[event.keyCode] == nil { pressedKeys[event.keyCode] = event }
        pump.resume()
    }

    func releaseKeys() {
        let held = pressedKeys.values
        pressedKeys.removeAll()
        let meta = settings.snapshot.optionAsMeta
        for press in held {
            share { raw in KeyEncoding.withEvent(press, state: UInt8(ROKAN_STATE_RELEASED), meta: meta) { rokan_term_key(raw, $0) } }
        }
    }

    func sendText(_ text: String) {
        var text = text
        guard share({ raw in text.withUTF8 { rokan_term_text(raw, $0.baseAddress, $0.count) } }) != nil else { return }
        pump.resume()
    }

    private func position(of event: NSEvent) -> (x: CGFloat, y: CGFloat) {
        let point = convert(event.locationInWindow, from: nil)
        return ((point.x - padding) / font.cellWidth, (bounds.height - padding - point.y) / font.cellHeight)
    }

    private func cell(at event: NSEvent) -> Cell {
        let position = position(of: event)
        let (x, y) = (max(0, position.x), max(0, position.y))
        let side = x - x.rounded(.down) < 0.5 ? ROKAN_SIDE_LEFT : ROKAN_SIDE_RIGHT
        let col = max(0, min(Int(x), Int(grid.cols) - 1))
        let row = max(0, min(Int(y), Int(grid.rows) - 1))
        return (UInt16(col), UInt16(row), UInt8(side))
    }

    private func drawnCell(at event: NSEvent) -> Cell? {
        let (x, y) = position(of: event)
        guard x >= 0, y >= 0, Int(x) < drawnCols, Int(y) < rowLayers.count else { return nil }
        return (UInt16(x), UInt16(y), UInt8(ROKAN_SIDE_LEFT))
    }

    @discardableResult private func mouse(_ event: NSEvent, button: Int, action: Int, at cell: Cell) -> Bool {
        var report = RokanMouseEvent(
            button: UInt8(button), action: UInt8(action), col: cell.col, row: cell.row, mods: KeyEncoding.mods(event.modifierFlags)
        )
        return send { rokan_term_mouse($0, &report) } ?? false
    }

    private func openLink(at cell: Cell) {
        let generation = drawnGeneration
        guard !inputLocked(), let uri = term({ Self.take(rokan_term_link_at($0, generation, cell.col, cell.row)) }) ?? nil else { return }
        TerminalLinks.handle(uri, window: window) { [weak self] in self?.inputLocked() ?? true }
    }

    private static func take(_ string: RokanString) -> String? {
        defer { rokan_string_free(string) }
        guard let ptr = string.ptr else { return nil }
        return String(decoding: UnsafeBufferPointer(start: ptr, count: string.len), as: UTF8.self)
    }
}
