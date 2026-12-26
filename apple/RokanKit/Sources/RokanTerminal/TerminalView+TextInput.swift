// Terminal NSTextInputClient. The marked string is the entire document, indexed from zero in UTF-16 units.
// An absent or out-of-bounds replacement range replaces the composition. Marked text stays local to the overlay.
//
// Use composition state at keyDown entry. Only an uncomposed key with unchanged characters can take the key
// path on insertion. Send transformed text and independent input-method commits as text. Anchor candidates
// to the drawn cursor in screen coordinates and clamp actualRange to the composition, including its end caret.
import AppKit
import CoreText

extension TerminalView: @preconcurrency NSTextInputClient {
    public func insertText(_ string: Any, replacementRange: NSRange) {
        let text = Self.plain(string)
        unmarkText()
        if let event = keyEvent, !keyComposing, event.characters == text {
            sendKey(event)
        } else {
            sendText(text)
        }
    }

    override public func doCommand(by selector: Selector) {
        guard let event = keyEvent, !keyComposing else { return }
        sendKey(event)
    }

    public func setMarkedText(_ string: Any, selectedRange: NSRange, replacementRange: NSRange) {
        let text = Self.plain(string)
        let whole = NSRange(location: 0, length: marked.utf16.count)
        let range = replacementRange.location != NSNotFound && NSMaxRange(replacementRange) <= whole.length ? replacementRange : whole
        marked = (marked as NSString).replacingCharacters(in: range, with: text)
        markedSelection = NSRange(location: range.location + selectedRange.location, length: selectedRange.length)
        showMarked()
    }

    public func unmarkText() {
        marked = ""
        showMarked()
    }

    public func hasMarkedText() -> Bool {
        !marked.isEmpty
    }

    public func markedRange() -> NSRange {
        marked.isEmpty ? NSRange(location: NSNotFound, length: 0) : NSRange(location: 0, length: marked.utf16.count)
    }

    public func selectedRange() -> NSRange {
        marked.isEmpty ? NSRange(location: NSNotFound, length: 0) : markedSelection
    }

    public func validAttributesForMarkedText() -> [NSAttributedString.Key] {
        []
    }

    public func attributedSubstring(forProposedRange range: NSRange, actualRange: NSRangePointer?) -> NSAttributedString? {
        nil
    }

    public func firstRect(forCharacterRange range: NSRange, actualRange: NSRangePointer?) -> NSRect {
        let length = marked.utf16.count
        let start = min(range.location, length)
        actualRange?.pointee = NSRange(location: start, length: min(range.length, length - start))
        let rect = convert(cellRect(col: cursorCell.col, row: cursorCell.row, span: 1), to: nil)
        return window?.convertToScreen(rect) ?? rect
    }

    public func characterIndex(for point: NSPoint) -> Int {
        NSNotFound
    }

    func caretMoved() {
        showMarked()
        inputContext?.invalidateCharacterCoordinates()
    }

    private func showMarked() {
        markedLayer.isHidden = marked.isEmpty
        guard !marked.isEmpty else { return }
        let string = NSAttributedString(string: marked, attributes: [
            .font: font.font(bold: false, italic: false),
            NSAttributedString.Key(kCTForegroundColorAttributeName as String): settings.theme.nsColor(.text).cgColor,
            .underlineStyle: NSUnderlineStyle.single.rawValue,
        ])
        let width = CTLineGetTypographicBounds(CTLineCreateWithAttributedString(string), nil, nil, nil)
        let cell = cellRect(col: cursorCell.col, row: cursorCell.row, span: 1)
        markedLayer.string = string
        markedLayer.backgroundColor = layer?.backgroundColor
        markedLayer.frame = CGRect(x: cell.minX, y: cell.minY, width: width.rounded(.up), height: cell.height)
    }

    private static func plain(_ string: Any) -> String {
        (string as? NSAttributedString)?.string ?? string as? String ?? ""
    }
}
