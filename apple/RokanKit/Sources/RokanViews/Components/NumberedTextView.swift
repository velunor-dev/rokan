// Plain text with a line number gutter that is not part of the text. The text storage says what an edit touched, and only
// that is searched for line breaks, so neither typing nor drawing counts from the top. A final line break starts no
// numbered line, `open` tells that there is one.
//
// Only what is seen is laid out. AppKit still lays out a whole paragraph at once and again after each edit, which takes
// seconds per key in a line of a megabyte. Stretches hands it out in shorter ones, and each of them starts a row.
import AppKit

class NumberedTextView: NSTextView, @MainActor NSTextStorageDelegate {
    var change: (() -> Void)?
    var highlighted: Int?
    var numberFont: NSFont?
    var numberColor = NSColor.tertiaryLabelColor
    var numberGap: CGFloat = 0
    var firstNumber: Int? = 1
    private(set) var starts: [Int] = []
    private(set) var open = true

    convenience init() {
        self.init(usingTextLayoutManager: false)
        layoutManager?.allowsNonContiguousLayout = true
        layoutManager?.typesetter = Stretches()
        textStorage?.delegate = self
        isRichText = false
        isAutomaticQuoteSubstitutionEnabled = false
        isAutomaticDashSubstitutionEnabled = false
        isAutomaticTextReplacementEnabled = false
        isAutomaticSpellingCorrectionEnabled = false
        allowsUndo = true
        isVerticallyResizable = true
        maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        autoresizingMask = [.width]
        textContainer?.widthTracksTextView = true
    }

    func number(at offset: Int) -> Int { starts.partition { $0 > offset } }

    func textStorage(
        _ storage: NSTextStorage, didProcessEditing mask: NSTextStorageEditActions, range: NSRange, changeInLength delta: Int
    ) {
        guard mask.contains(.editedCharacters) else { return }
        if open { starts.append(storage.length - delta) }
        let (first, last) = (number(at: range.location), number(at: range.upperBound - delta))
        for index in last..<starts.count { starts[index] += delta }
        var found: [Int] = []
        withUnsafeTemporaryAllocation(of: unichar.self, capacity: 1 << 14) { buffer in
            for at in stride(from: range.location, to: range.upperBound, by: buffer.count) {
                let count = min(buffer.count, range.upperBound - at)
                storage.mutableString.getCharacters(buffer.baseAddress!, range: NSRange(location: at, length: count))
                for index in 0..<count where buffer[index] == 0x0A { found.append(at + index + 1) }
            }
        }
        starts.replaceSubrange(first..<last, with: found)
        open = starts.last == storage.length
        if open { starts.removeLast() }
        edited(line: first - 1)
    }

    func edited(line: Int) {}

    override func didChangeText() {
        super.didChangeText()
        highlighted = nil
        change?()
        needsDisplay = true
    }

    override func drawBackground(in rect: NSRect) {
        super.drawBackground(in: rect)
        guard let layoutManager, let container = textContainer, let firstNumber else { return }
        let start = textContainerOrigin
        let area = NSRect(x: 0, y: rect.minY - start.y, width: max(rect.maxX - start.x, 1), height: rect.height)
        let visible = layoutManager.glyphRange(forBoundingRect: area, in: container)
        guard visible.length > 0 else { return }
        for number in max(number(at: layoutManager.characterIndexForGlyph(at: visible.location)), 1)..<(starts.count + 1) {
            let glyph = layoutManager.glyphIndexForCharacter(at: starts[number - 1])
            if glyph >= NSMaxRange(visible) { break }
            let row = layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).offsetBy(dx: start.x, dy: start.y)
            if number == highlighted {
                NSColor.systemRed.withAlphaComponent(0.14).setFill()
                row.fill()
            }
            drawNumber(firstNumber + number - 1, in: row)
        }
    }

    func drawNumber(_ number: Int, in row: NSRect) {
        guard let numberFont else { return }
        let attributes: [NSAttributedString.Key: Any] = [.font: numberFont, .foregroundColor: numberColor]
        let label = String(number) as NSString
        let size = label.size(withAttributes: attributes)
        let x = textContainerOrigin.x - numberGap - size.width
        label.draw(at: NSPoint(x: x, y: numberTop(size.height, in: row)), withAttributes: attributes)
    }

    func numberTop(_ height: CGFloat, in row: NSRect) -> CGFloat { row.minY }
}

extension Array {
    func partition(_ passes: (Element) -> Bool) -> Int {
        var (low, high) = (0, count)
        while low < high {
            let middle = (low + high) / 2
            if passes(self[middle]) { high = middle } else { low = middle + 1 }
        }
        return low
    }
}

private final class Stretches: NSATSTypesetter {
    private static let length = 4096

    override func setParagraphGlyphRange(_ paragraph: NSRange, separatorGlyphRange separator: NSRange) {
        let part = NSRange(location: paragraph.location, length: min(paragraph.length, Self.length))
        super.setParagraphGlyphRange(
            part, separatorGlyphRange: part == paragraph ? separator : NSRange(location: part.upperBound, length: 0)
        )
    }
}
