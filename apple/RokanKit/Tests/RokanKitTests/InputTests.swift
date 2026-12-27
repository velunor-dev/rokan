// Terminal input and composition tests share TerminalViewTests.scene and use a private pasteboard.
// An offscreen test window cannot drive the system input method, so inject textInputHandler for composition.
// Keep kitty byte expectations aligned with the core's input_keys_kitty_event_types_all_as_escapes.
import AppKit
import Carbon.HIToolbox
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
import Testing

extension TerminalViewTests.Scene {
    func outbound() -> String {
        String(decoding: fixture.app.mockOutbound(session: id), as: UTF8.self)
    }

    func keyEvent(
        _ type: NSEvent.EventType = .keyDown, _ characters: String, ignoring: String? = nil,
        _ flags: NSEvent.ModifierFlags = [], code: Int
    ) -> NSEvent {
        NSEvent.keyEvent(
            with: type, location: .zero, modifierFlags: flags, timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: characters, charactersIgnoringModifiers: ignoring ?? characters, isARepeat: false, keyCode: UInt16(code)
        )!
    }

    func press(_ characters: String, ignoring: String? = nil, _ flags: NSEvent.ModifierFlags = [], code: Int) -> String {
        view.keyDown(with: keyEvent(.keyDown, characters, ignoring: ignoring, flags, code: code))
        view.keyUp(with: keyEvent(.keyUp, characters, ignoring: ignoring, flags, code: code))
        return outbound()
    }

    func point(col: Double, row: Double) -> NSPoint {
        let font = view.font
        let local = NSPoint(
            x: view.padding + col * font.cellWidth, y: view.bounds.height - view.padding - row * font.cellHeight
        )
        return view.convert(local, to: nil)
    }

    func mouse(_ type: NSEvent.EventType, col: Double, row: Double, _ flags: NSEvent.ModifierFlags = [], clicks: Int = 1) -> NSEvent {
        NSEvent.mouseEvent(
            with: type, location: point(col: col, row: row), modifierFlags: flags, timestamp: 0,
            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: clicks, pressure: 1
        )!
    }

    func click(col: Double, row: Double, _ flags: NSEvent.ModifierFlags = [], clicks: Int = 1) {
        view.mouseDown(with: mouse(.leftMouseDown, col: col, row: row, flags, clicks: clicks))
        view.mouseUp(with: mouse(.leftMouseUp, col: col, row: row, flags, clicks: clicks))
    }

    func drag(from: (Double, Double), to: (Double, Double), _ flags: NSEvent.ModifierFlags = []) {
        view.mouseDown(with: mouse(.leftMouseDown, col: from.0, row: from.1, flags))
        view.mouseDragged(with: mouse(.leftMouseDragged, col: to.0, row: to.1, flags))
        view.mouseUp(with: mouse(.leftMouseUp, col: to.0, row: to.1, flags))
    }

    func selected() -> Set<[Int]> {
        view.handle?.withFrame { f in
            let frame = f.pointee
            let cols = Int(frame.cols)
            return Set((0..<(cols * Int(frame.rows))).filter { frame.cells[$0].flags & ROKAN_CELL_SELECTED != 0 }.map { [$0 % cols, $0 / cols] })
        } ?? []
    }
}

@MainActor final class RecordingAttachments: TerminalAttachments {
    var accepting = true
    var taking = false
    private(set) var asked: [String] = []
    private(set) var taken: [(pasteboard: NSPasteboard, view: TerminalView, pasted: Bool)] = []

    func accepts(_ pasteboard: NSPasteboard, session: String) -> Bool {
        asked.append(session)
        return accepting
    }

    func take(_ pasteboard: NSPasteboard, into view: TerminalView, pasted: Bool) -> Bool {
        taken.append((pasteboard, view, pasted))
        return taking
    }
}

@MainActor @Suite(.serialized) struct InputTests {
    private func scene(ssh: Bool = false) async throws -> TerminalViewTests.Scene {
        let s = try await TerminalViewTests.scene(ssh: ssh)
        _ = s.outbound()
        return s
    }

    private func cells(_ cols: ClosedRange<Int>, _ rows: ClosedRange<Int>) -> Set<[Int]> {
        Set(cols.flatMap { col in rows.map { [col, $0] } })
    }

    @Test func keyBytes() async throws {
        let s = try await scene()
        defer { s.close() }
        #expect(s.press("\u{3}", ignoring: "c", .control, code: kVK_ANSI_C) == "\u{3}")
        #expect(s.press("a", code: kVK_ANSI_A) == "a")
        #expect(s.press("\r", code: kVK_Return) == "\r")
        let left = String(UnicodeScalar(UInt16(NSLeftArrowFunctionKey))!)
        #expect(s.press(left, [.numericPad, .function], code: kVK_LeftArrow) == "\u{1b}[D")
        s.feed("\u{1b}[?1h")
        #expect(s.press(left, [.numericPad, .function], code: kVK_LeftArrow) == "\u{1b}OD")
        #expect(s.press("π", ignoring: "p", .option, code: kVK_ANSI_P) == "π")
        let view = s.view
        let system = view.textInputHandler
        let none = NSRange(location: NSNotFound, length: 0)
        view.textInputHandler = { event in
            switch (event.charactersIgnoringModifiers, view.hasMarkedText()) {
            case ("e", false): view.setMarkedText("\u{b4}", selectedRange: NSRange(location: 1, length: 0), replacementRange: none)
            case ("e", true): view.insertText("é", replacementRange: none)
            default: system(event)
            }
        }
        #expect(s.press("", ignoring: "e", .option, code: kVK_ANSI_E) == "")
        #expect(s.press("e", code: kVK_ANSI_E) == "é")
        view.textInputHandler = system
        #expect(s.press("\t", code: kVK_Tab) == "\t")
        #expect(s.press("\u{1b}", code: kVK_Escape) == "\u{1b}")

        s.feed("\u{1b}[>11u")
        let control = s.keyEvent(.keyDown, "\u{3}", ignoring: "c", .control, code: kVK_ANSI_C)
        s.view.keyDown(with: control)
        #expect(s.outbound() == "\u{1b}[99;5u")
        s.view.keyUp(with: s.keyEvent(.keyUp, "\u{3}", ignoring: "c", .control, code: kVK_ANSI_C))
        #expect(s.outbound() == "\u{1b}[99;5:3u")
        let leftShift = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.shift.rawValue | 0x2)
        s.view.flagsChanged(with: s.keyEvent(.flagsChanged, "", leftShift, code: kVK_Shift))
        #expect(s.outbound() == "\u{1b}[57441;2u")
        s.view.flagsChanged(with: s.keyEvent(.flagsChanged, "", [], code: kVK_Shift))
        #expect(s.outbound() == "\u{1b}[57441;1:3u")
    }

    @Test func optionAsMeta() async throws {
        let s = try await scene()
        defer { s.close() }
        let left = String(UnicodeScalar(UInt16(NSLeftArrowFunctionKey))!)
        let arrow = { s.press(left, [.numericPad, .function, .option], code: kVK_LeftArrow) }
        #expect(s.press("\u{e5}", ignoring: "a", .option, code: kVK_ANSI_A) == "\u{e5}")
        #expect(arrow() == "\u{1b}[1;3D")
        try await s.fixture.model.settings.setOptionAsMeta(true)
        #expect(s.press("\u{e5}", ignoring: "a", .option, code: kVK_ANSI_A) == "\u{1b}a")
        #expect(s.press("\u{c5}", ignoring: "A", [.option, .shift], code: kVK_ANSI_A) == "\u{1b}A")
        #expect(s.press("", ignoring: "e", .option, code: kVK_ANSI_E) == "\u{1b}e")
        #expect(s.press("\u{7f}", [.option], code: kVK_Delete) == "\u{1b}\u{7f}")
        #expect(arrow() == "\u{1b}[1;3D")
        try await s.fixture.model.settings.setOptionAsMeta(false)
        #expect(s.press("\u{e5}", ignoring: "a", .option, code: kVK_ANSI_A) == "\u{e5}")
    }

    @Test func kittyReportsAShiftedKeyByItsUnshiftedCharacter() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[>11u")
        #expect(s.press("!", [.shift], code: kVK_ANSI_1) == "\u{1b}[49;2u\u{1b}[49;2:3u")
        try await s.fixture.model.settings.setOptionAsMeta(true)
        #expect(s.press("\u{2044}", ignoring: "!", [.option, .shift], code: kVK_ANSI_1) == "\u{1b}[49;4u\u{1b}[49;4:3u")
        #expect(s.press("\u{b1}", ignoring: "+", [.option, .shift], code: kVK_ANSI_Equal) == "\u{1b}[61;4u\u{1b}[61;4:3u")
        try await s.fixture.model.settings.setOptionAsMeta(false)
    }

    @Test func kittyReleaseKeepsPressIdentity() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[>11u")
        let view = s.view
        view.textInputHandler = { view.insertText($0.characters ?? "", replacementRange: NSRange(location: NSNotFound, length: 0)) }
        view.keyDown(with: s.keyEvent(.keyDown, "π", ignoring: "p", .option, code: kVK_ANSI_P))
        let press = s.outbound()
        #expect(press.hasPrefix("\u{1b}[960"))
        s.view.keyUp(with: s.keyEvent(.keyUp, "p", code: kVK_ANSI_P))
        #expect(s.outbound() == "\u{1b}[960;1:3u")
        s.view.keyUp(with: s.keyEvent(.keyUp, "p", code: kVK_ANSI_P))
        #expect(s.outbound().isEmpty)
    }

    @Test func focusLossReleasesHeldKeys() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[>11u")
        s.window.key = true
        #expect(s.window.makeFirstResponder(s.view))
        s.view.keyDown(with: s.keyEvent(.keyDown, "\u{3}", ignoring: "c", .control, code: kVK_ANSI_C))
        #expect(s.outbound() == "\u{1b}[99;5u")
        #expect(s.window.makeFirstResponder(nil))
        #expect(s.outbound() == "\u{1b}[99;5:3u")
        s.view.keyUp(with: s.keyEvent(.keyUp, "\u{3}", ignoring: "c", .control, code: kVK_ANSI_C))
        #expect(s.outbound().isEmpty)
    }

    @Test func modifierLocation() async throws {
        let s = try await scene()
        defer { s.close() }
        let rightShift = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.shift.rawValue | 0x4)
        let event = s.keyEvent(.flagsChanged, "", rightShift, code: kVK_RightShift)
        let encoded = KeyEncoding.withEvent(event, state: UInt8(ROKAN_STATE_PRESSED)) { $0.pointee }
        #expect(encoded?.location == UInt8(ROKAN_LOCATION_RIGHT))
        #expect(encoded?.named_key == UInt32(ROKAN_KEY_SHIFT))
        #expect(encoded?.mods == ROKAN_MOD_SHIFT)
        #expect(KeyEncoding.withEvent(s.keyEvent(.flagsChanged, "", .capsLock, code: kVK_CapsLock), state: 0) { _ in true } == nil)
    }

    @Test func imeComposition() async throws {
        let s = try await scene()
        defer { s.close() }
        s.view.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(s.outbound().isEmpty)
        #expect(s.view.hasMarkedText())
        #expect(s.view.markedRange() == NSRange(location: 0, length: 5))
        #expect(!s.view.markedLayer.isHidden)
        s.tick()
        #expect(!s.lines.joined().contains("zhong"))
        s.view.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(s.outbound() == "中文")
        #expect(s.view.markedLayer.isHidden)
        #expect(!s.view.hasMarkedText())
    }

    @Test func imeSeesCommandWhileComposing() async throws {
        let s = try await scene()
        defer { s.close() }
        let view = s.view
        var handled: [String] = []
        view.textInputHandler = { handled.append($0.charactersIgnoringModifiers ?? "") }
        view.setMarkedText("zh", selectedRange: NSRange(location: 2, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        view.keyDown(with: s.keyEvent(.keyDown, "a", .command, code: kVK_ANSI_A))
        #expect(handled == ["a"])
        #expect(s.outbound().isEmpty)
    }

    @Test func imeReplacesInsideComposition() async throws {
        let s = try await scene()
        defer { s.close() }
        let view = s.view
        let none = NSRange(location: NSNotFound, length: 0)
        view.setMarkedText("\u{1F600}ab", selectedRange: NSRange(location: 4, length: 0), replacementRange: none)
        view.setMarkedText("X", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange(location: 2, length: 1))
        #expect(view.marked == "\u{1F600}Xb")
        #expect(view.selectedRange() == NSRange(location: 3, length: 0))
        #expect(view.markedRange() == NSRange(location: 0, length: 4))
        view.setMarkedText("c", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange(location: 4, length: 0))
        #expect(view.marked == "\u{1F600}Xbc")
        view.setMarkedText("new", selectedRange: NSRange(location: 3, length: 0), replacementRange: none)
        #expect(view.marked == "new")
        #expect(s.outbound().isEmpty)
    }

    @Test func imeReturnCommits() async throws {
        let s = try await scene()
        defer { s.close() }
        let view = s.view
        view.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        view.textInputHandler = { event in
            if Int(event.keyCode) == kVK_Return { view.insertText(view.marked, replacementRange: NSRange(location: NSNotFound, length: 0)) }
        }
        #expect(s.press("\r", code: kVK_Return) == "zhong")
        #expect(view.markedLayer.isHidden)
    }

    @Test func imeCandidateRect() async throws {
        let s = try await scene()
        defer { s.close() }
        let expected = { (col: Int) in
            s.window.convertToScreen(s.view.convert(s.view.cellRect(col: col, row: 0, span: 1), to: nil))
        }
        let range = NSRange(location: 0, length: 0)
        #expect(s.view.firstRect(forCharacterRange: range, actualRange: nil) == expected(0))
        s.view.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        var actual = NSRange(location: NSNotFound, length: 0)
        _ = s.view.firstRect(forCharacterRange: NSRange(location: 2, length: 10), actualRange: &actual)
        #expect(actual == NSRange(location: 2, length: 3))
        s.view.unmarkText()
        s.feed("abc")
        s.tick()
        #expect(s.view.firstRect(forCharacterRange: range, actualRange: nil) == expected(3))
        #expect(expected(3) != expected(0))
    }

    @Test func copyPaste() async throws {
        let s = try await scene()
        defer { s.close() }
        let pasteboard = NSPasteboard(name: .init("rokan-test"))
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        s.view.pasteboard = pasteboard
        s.feed("ab cd")
        s.drag(from: (0.25, 0.5), to: (1.75, 0.5))
        var copies: [Bool] = []
        s.view.onCopy = { copies.append($0) }
        s.view.copy(nil)
        #expect(copies == [true])
        #expect(pasteboard.string(forType: .string) == "ab")
        s.view.paste(nil)
        #expect(s.outbound() == "ab")
        s.feed("\u{1b}[?2004h")
        s.view.paste(nil)
        #expect(s.outbound() == "\u{1b}[200~ab\u{1b}[201~")
    }

    @Test func textStillPastesAsText() async throws {
        let s = try await scene()
        defer { s.close() }
        let pasteboard = NSPasteboard(name: .init("rokan-test-attachments-paste"))
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        pasteboard.setString("ab", forType: .string)
        s.view.pasteboard = pasteboard
        s.view.paste(nil)
        #expect(s.outbound() == "ab")
        let attachments = RecordingAttachments()
        s.view.attachments = attachments
        s.view.paste(nil)
        #expect(s.outbound() == "ab")
        attachments.taking = true
        s.view.paste(nil)
        #expect(s.outbound().isEmpty)
        #expect(attachments.taken.count == 2)
        #expect(attachments.taken.allSatisfy { $0.pasteboard === pasteboard && $0.view === s.view && $0.pasted })
        #expect(attachments.asked.isEmpty)
    }

    @Test func theViewAcceptsFileURLDrags() async throws {
        let s = try await scene()
        defer { s.close() }
        #expect(s.view.registeredDraggedTypes == [.fileURL])
        let info = DragInfo([FileManager.default.temporaryDirectory.appending(path: "rokan-terminal-drop.png") as NSURL])
        defer { info.draggingPasteboard.releaseGlobally() }
        let operations = { (s.view.draggingEntered(info), s.view.draggingUpdated(info)) }
        #expect(operations() == ([], []))
        let attachments = RecordingAttachments()
        s.view.attachments = attachments
        #expect(operations() == (.copy, .copy))
        attachments.accepting = false
        #expect(operations() == ([], []))
        #expect(attachments.asked == Array(repeating: s.id, count: 4))
        #expect(attachments.taken.isEmpty)
    }

    @Test func aDropIsCheckedAgainWhenItLands() async throws {
        let s = try await scene()
        defer { s.close() }
        let field = NSTextField(frame: NSRect(x: 0, y: 500, width: 100, height: 20))
        s.window.contentView!.addSubview(field)
        #expect(s.window.makeFirstResponder(field))
        let other = s.window.firstResponder
        #expect(other !== s.view)
        let info = DragInfo([FileManager.default.temporaryDirectory.appending(path: "rokan-terminal-drop.png") as NSURL])
        defer { info.draggingPasteboard.releaseGlobally() }
        let attachments = RecordingAttachments()
        s.view.attachments = attachments
        #expect(s.view.draggingEntered(info) == .copy)
        attachments.accepting = false
        #expect(!s.view.performDragOperation(info))
        #expect(attachments.taken.isEmpty)
        #expect(s.window.firstResponder === other)

        attachments.accepting = true
        attachments.taking = true
        #expect(s.view.performDragOperation(info))
        #expect(attachments.taken.count == 1)
        let taken = try #require(attachments.taken.first)
        #expect(taken.pasteboard === info.draggingPasteboard && taken.view === s.view && !taken.pasted)
        #expect(s.window.firstResponder === s.view)
    }

    @Test func typedCountsWhatTheUserSent() async throws {
        let s = try await scene()
        defer { s.close() }
        let pasteboard = NSPasteboard(name: .init("rokan-test-typed-paste"))
        defer { pasteboard.releaseGlobally() }
        pasteboard.clearContents()
        pasteboard.setString("ls", forType: .string)
        s.view.pasteboard = pasteboard
        let start = s.view.typed
        #expect(s.press("a", code: kVK_ANSI_A) == "a")
        #expect(s.view.typed == start + 1)
        let leftShift = NSEvent.ModifierFlags(rawValue: NSEvent.ModifierFlags.shift.rawValue | 0x2)
        s.view.flagsChanged(with: s.keyEvent(.flagsChanged, "", leftShift, code: kVK_Shift))
        s.view.flagsChanged(with: s.keyEvent(.flagsChanged, "", [], code: kVK_Shift))
        #expect(s.outbound().isEmpty)
        #expect(s.view.typed == start + 1)
        s.view.sendText("b")
        #expect(s.outbound() == "b")
        #expect(s.view.typed == start + 2)
        s.view.paste(nil)
        #expect(s.outbound() == "ls")
        #expect(s.view.typed == start + 3)
        #expect(s.view.insert("/tmp/x.png "))
        #expect(s.outbound() == "/tmp/x.png ")
        s.feed("\u{1b}[?1000h")
        s.click(col: 2.5, row: 1.5)
        #expect(s.outbound().hasPrefix("\u{1b}[M"))
        #expect(s.view.typed == start + 3)
    }

    @Test func insertOnAClosedViewDoesNothing() async throws {
        let s = try await scene()
        defer { s.close() }
        s.view.close()
        #expect(s.session()?.status == .connected)
        #expect(!s.view.insert("/tmp/x.png "))
        #expect(s.outbound().isEmpty)
    }

    @Test func rightClickHonorsMouseReportingAndLock() async throws {
        let s = try await scene()
        defer { s.close() }
        var clicks: [NSPoint] = []
        s.view.onContextMenu = { clicks.append($0) }
        let event = s.mouse(.rightMouseDown, col: 2, row: 1)
        s.view.rightMouseDown(with: event)
        #expect(clicks == [event.locationInWindow])
        s.feed("\u{1b}[?1000h")
        s.view.rightMouseDown(with: event)
        #expect(s.outbound().hasPrefix("\u{1b}[M"))
        s.feed("\u{1b}[?1000l")
        s.view.inputLocked = { true }
        s.view.rightMouseDown(with: event)
        #expect(clicks.count == 1)
    }

    @Test func mouseSelection() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("hello world\r\nsecond line\r\nthird")
        s.click(col: 7.5, row: 0.5, clicks: 2)
        #expect(s.selected() == cells(6...10, 0...0))
        s.click(col: 2.5, row: 1.5, clicks: 3)
        #expect(s.selected() == cells(0...(Int(s.view.grid.cols) - 1), 1...1))
        s.drag(from: (1.25, 0.5), to: (3.75, 2.5), .option)
        #expect(s.selected() == cells(1...3, 0...2))

        s.feed("\u{1b}[?1000h")
        s.click(col: 2.5, row: 1.5)
        #expect(s.outbound().hasPrefix("\u{1b}[M"))
        s.drag(from: (0.25, 0.5), to: (3.75, 0.5), .shift)
        #expect(s.outbound().isEmpty)
        #expect(s.selected() == cells(0...3, 0...0))
    }

    @Test func middleButtonReportsPressDragAndReleaseOnlyInMouseMode() async throws {
        let s = try await scene()
        defer { s.close() }
        func middle(_ type: NSEvent.EventType, col: Double, row: Double) -> NSEvent {
            let event = s.mouse(type, col: col, row: row).cgEvent!
            event.setIntegerValueField(.mouseEventButtonNumber, value: 2)
            return NSEvent(cgEvent: event)!
        }
        let down = middle(.otherMouseDown, col: 2.5, row: 1.5)
        let drag = middle(.otherMouseDragged, col: 3.5, row: 2.5)
        let up = middle(.otherMouseUp, col: 3.5, row: 2.5)
        #expect([down, drag, up].map(\.buttonNumber) == [2, 2, 2])
        func gesture() {
            s.view.otherMouseDown(with: down)
            s.view.otherMouseDragged(with: drag)
            s.view.otherMouseUp(with: up)
        }
        gesture()
        #expect(s.outbound().isEmpty)
        s.feed("\u{1b}[?1002h\u{1b}[?1006h")
        gesture()
        #expect(s.outbound() == "\u{1b}[<1;3;2M\u{1b}[<33;4;3M\u{1b}[<1;4;3m")
    }

    @Test func wheel() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed((0..<80).map { "line \($0)\r\n" }.joined())
        let offset = { s.frame()?.display_offset }
        let scroll = { (units: CGScrollEventUnit, amount: Int32) in
            let event = NSEvent(cgEvent: CGEvent(scrollWheelEvent2Source: CGEventSource(stateID: .privateState), units: units, wheelCount: 1, wheel1: amount, wheel2: 0, wheel3: 0)!)!
            s.view.scrollWheel(with: event)
        }
        let step = Int32((s.view.font.cellHeight * 0.6).rounded())
        scroll(.pixel, step)
        #expect(offset() == 0)
        scroll(.pixel, step)
        #expect(offset() == 1)
        scroll(.line, 3)
        #expect(offset() == 4)
    }

    @Test func focusReport() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[?1004h")
        let post = { (name: Notification.Name) in NotificationCenter.default.post(name: name, object: s.window) }
        #expect(s.window.makeFirstResponder(s.view))
        #expect(s.outbound().isEmpty)
        s.window.key = true
        post(NSWindow.didBecomeKeyNotification)
        #expect(s.outbound() == "\u{1b}[I")
        post(NSWindow.didBecomeKeyNotification)
        #expect(s.window.makeFirstResponder(s.view))
        #expect(s.outbound().isEmpty)
        s.window.key = false
        post(NSWindow.didResignKeyNotification)
        #expect(s.outbound() == "\u{1b}[O")
        #expect(s.window.makeFirstResponder(nil))
        #expect(s.outbound().isEmpty)
        s.window.key = true
        post(NSWindow.didBecomeKeyNotification)
        #expect(s.outbound().isEmpty)
        #expect(s.window.makeFirstResponder(s.view))
        #expect(s.outbound() == "\u{1b}[I")
    }

    @Test(arguments: [false, true]) func terminalZoomShortcut(plus: Bool) async throws {
        let s = try await scene()
        defer { s.close() }
        let settings = s.settings
        let registry = s.view.registry
        registry.register(.terminalZoomIn) { Task { @MainActor in try? await settings.terminalZoomIn() } }
        registry.register(.zoomIn) { Task { @MainActor in try? await settings.zoomIn() } }
        let menu = NSMenu()
        let item = NSMenuItem(title: "", action: #selector(MenuStub.run), keyEquivalent: plus ? "+" : "=")
        let ran = MenuStub { registry.perform(.zoomIn) }
        item.target = ran
        menu.addItem(item)
        let send = { (event: NSEvent) in
            if !s.window.performKeyEquivalent(with: event) { _ = menu.performKeyEquivalent(with: event) }
        }
        let zoom = plus
            ? s.keyEvent(.keyDown, "+", [.command, .shift], code: kVK_ANSI_Equal) : s.keyEvent(.keyDown, "=", .command, code: kVK_ANSI_Equal)
        let size = settings.snapshot.terminalFontSize
        #expect(s.window.makeFirstResponder(s.view))
        send(zoom)
        try await s.fixture.waitUntil { settings.snapshot.terminalFontSize == size + 1 }
        #expect(settings.snapshot.uiScale == 100)

        if !plus {
            let field = NSTextField(frame: NSRect(x: 0, y: 500, width: 100, height: 20))
            s.window.contentView!.addSubview(field)
            #expect(s.window.makeFirstResponder(field))
            send(zoom)
            try await s.fixture.waitUntil { settings.snapshot.uiScale == 110 }
            #expect(settings.snapshot.terminalFontSize == size + 1)
        }
        withExtendedLifetime(ran) {}
    }

    @Test func commandArrowsReachThePromptActions() async throws {
        let s = try await scene()
        defer { s.close() }
        let registry = s.view.registry
        let previous = Counter(), next = Counter()
        registry.register(.previousPrompt) { previous.value += 1 }
        registry.register(.nextPrompt) { next.value += 1 }
        let arrows: NSEvent.ModifierFlags = [.command, .numericPad, .function]
        let up = s.keyEvent(.keyDown, "\u{F700}", arrows, code: kVK_UpArrow)
        let down = s.keyEvent(.keyDown, "\u{F701}", arrows, code: kVK_DownArrow)
        #expect(s.window.makeFirstResponder(s.view))
        #expect(s.window.performKeyEquivalent(with: up))
        #expect(s.window.performKeyEquivalent(with: down))
        #expect((previous.value, next.value) == (1, 1))

        let field = NSTextField(frame: NSRect(x: 0, y: 500, width: 100, height: 20))
        s.window.contentView!.addSubview(field)
        #expect(s.window.makeFirstResponder(field))
        _ = s.window.performKeyEquivalent(with: up)
        _ = s.window.performKeyEquivalent(with: down)
        #expect((previous.value, next.value) == (1, 1))
    }

    @Test func f21to35() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[>1u")
        #expect(s.press("\u{3}", ignoring: "c", .control, code: kVK_ANSI_C) == "\u{1b}[99;5u")
        let function = { (offset: Int) in String(UnicodeScalar(UInt16(NSF21FunctionKey + offset))!) }
        #expect(s.press(function(0), [.function], code: 0x7F) == "\u{1b}[57384u")
        #expect(s.press(function(14), [.function], code: 0x7F) == "\u{1b}[57398u")
    }

    @Test func nonKeyEventRejected() async throws {
        let s = try await scene()
        defer { s.close() }
        let mouse = s.mouse(.leftMouseDown, col: 1, row: 1)
        #expect(KeyEncoding.withEvent(mouse, state: UInt8(ROKAN_STATE_PRESSED)) { _ in true } == nil)
        #expect(!KeyEncoding.isNamed(mouse))
        #expect(KeyEncoding.modifierDown(mouse) == nil)
    }

    @Test func releaseNotRepeat() async throws {
        let s = try await scene()
        defer { s.close() }
        s.feed("\u{1b}[>11u")
        #expect(s.view.pressedKeys.isEmpty)
        let repeated = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: .control, timestamp: 0, windowNumber: s.window.windowNumber, context: nil,
            characters: "\u{3}", charactersIgnoringModifiers: "c", isARepeat: true, keyCode: UInt16(kVK_ANSI_C)
        )!
        s.view.keyDown(with: repeated)
        #expect(s.outbound() == "\u{1b}[99;5:2u")
        s.view.keyUp(with: s.keyEvent(.keyUp, "\u{3}", ignoring: "c", .control, code: kVK_ANSI_C))
        #expect(s.outbound() == "\u{1b}[99;5:3u")
    }

    @Test func firstRectCaretAtEnd() async throws {
        let s = try await scene()
        defer { s.close() }
        s.view.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        var actual = NSRange(location: NSNotFound, length: 0)
        _ = s.view.firstRect(forCharacterRange: NSRange(location: 5, length: 0), actualRange: &actual)
        #expect(actual == NSRange(location: 5, length: 0))
        _ = s.view.firstRect(forCharacterRange: NSRange(location: NSNotFound, length: 0), actualRange: &actual)
        #expect(actual == NSRange(location: 5, length: 0))
    }
}

@MainActor final class MenuStub: NSObject {
    private let action: @MainActor () -> Void

    init(_ action: @escaping @MainActor () -> Void) {
        self.action = action
    }

    @objc func run() {
        action()
    }
}
