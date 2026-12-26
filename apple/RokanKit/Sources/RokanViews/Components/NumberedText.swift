// Plain text with a line number gutter that is not part of the text. Line starts are found once per change, so drawing
// a visible part never counts from the top. A final line break starts no numbered line.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct NumberedText: NSViewRepresentable {
    @Binding var text: String
    var editable = true
    var line: UInt32?
    let label: String
    let theme: Theme

    final class Editor: NSTextView {
        var change: ((String) -> Void)?
        var highlighted: Int?
        var numberFont: NSFont?
        private(set) var starts: [Int] = []

        override var string: String {
            didSet { findLines() }
        }

        private func findLines() {
            let chars = string as NSString
            starts = []
            var offset = 0
            while offset < chars.length {
                starts.append(offset)
                offset = NSMaxRange(chars.lineRange(for: NSRange(location: offset, length: 0)))
            }
        }

        func number(at offset: Int) -> Int {
            var (low, high) = (0, starts.count)
            while low < high {
                let middle = (low + high) / 2
                if starts[middle] <= offset { low = middle + 1 } else { high = middle }
            }
            return low
        }

        override func didChangeText() {
            super.didChangeText()
            findLines()
            highlighted = nil
            change?(string)
            needsDisplay = true
        }

        override func drawBackground(in rect: NSRect) {
            super.drawBackground(in: rect)
            guard let layoutManager, let container = textContainer, let numberFont else { return }
            let start = textContainerOrigin
            let attributes: [NSAttributedString.Key: Any] = [.font: numberFont, .foregroundColor: NSColor.tertiaryLabelColor]
            let visible = layoutManager.glyphRange(forBoundingRect: rect.offsetBy(dx: -start.x, dy: -start.y), in: container)
            guard visible.length > 0 else { return }
            for number in max(number(at: layoutManager.characterIndexForGlyph(at: visible.location)), 1)..<(starts.count + 1) {
                let glyph = layoutManager.glyphIndexForCharacter(at: starts[number - 1])
                if glyph >= NSMaxRange(visible) { break }
                let row = layoutManager.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).offsetBy(dx: start.x, dy: start.y)
                if number == highlighted {
                    NSColor.systemRed.withAlphaComponent(0.14).setFill()
                    row.fill()
                }
                let label = String(number) as NSString
                label.draw(at: NSPoint(x: start.x - label.size(withAttributes: attributes).width, y: row.minY), withAttributes: attributes)
            }
        }
    }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = OverlayScrollView()
        scroll.hasVerticalScroller = true
        let editor = Editor(frame: .zero)
        editor.isEditable = editable
        editor.isRichText = false
        editor.isAutomaticQuoteSubstitutionEnabled = false
        editor.isAutomaticDashSubstitutionEnabled = false
        editor.isAutomaticTextReplacementEnabled = false
        editor.isAutomaticSpellingCorrectionEnabled = false
        editor.allowsUndo = true
        editor.isVerticallyResizable = true
        editor.autoresizingMask = [.width]
        editor.textContainer?.widthTracksTextView = true
        scroll.documentView = editor
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let editor = scroll.documentView as? Editor else { return }
        scroll.styleOverlayScrollers(theme)
        editor.setAccessibilityLabel(label)
        editor.font = theme.font(.mono)
        editor.numberFont = theme.font(.numericSmall)
        editor.textContainerInset = NSSize(width: CGFloat(theme.metrics.h44), height: theme.spacing(1))
        editor.backgroundColor = NSColor(theme.color(.field))
        editor.textColor = NSColor(theme.color(.text))
        if editor.string != text && !editor.hasMarkedText() { editor.string = text }
        editor.change = { text = $0 }
        editor.highlighted = line.map(Int.init)
        editor.needsDisplay = true
    }
}
