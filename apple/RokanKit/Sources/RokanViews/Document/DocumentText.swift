// The text of a document window: the terminal's font and colours, and rows of one height whatever font a character falls
// back to. The colours of the syntax are temporary attributes, set by DocumentModel. Matches are drawn below the text.
//
// The model owns the view, so that text, selection and undo outlast a lock, which takes it out of the window.
// DocumentTextArea keeps it at its size while it is out, as an empty frame would lay the whole text out again.
// Without wrapping only the rows on screen are measured, so the view grows sideways as wider ones come up.
// shortcut: the core does not tell its terminal palette, so its built-in one is repeated here, read it from the theme
// snapshot once that has it.
import AppKit
import RokanCore
import RokanKit
import RokanTerminal
import SwiftUI

enum TerminalPalette {
    static let foreground = color(0xD8D8D8)
    static let ansi = [
        0x181818, 0xAC4242, 0x90A959, 0xF4BF75, 0x6A9FB5, 0xAA759F, 0x75B5AA, 0xD8D8D8,
        0x6B6B6B, 0xC55555, 0xAAC474, 0xFECA88, 0x82B8C8, 0xC28CB8, 0x93D3C3, 0xF8F8F8,
    ].map(color)

    private static func color(_ hex: Int) -> NSColor {
        NSColor(
            srgbRed: CGFloat(hex >> 16) / 255, green: CGFloat(hex >> 8 & 0xFF) / 255, blue: CGFloat(hex & 0xFF) / 255, alpha: 1
        )
    }
}

final class DocumentTextView: NumberedTextView, @MainActor NSLayoutManagerDelegate {
    struct Style: Equatable {
        let theme: Theme
        let family: String
        let size: CGFloat
    }

    var version = 0
    var touched: Int?
    var matches: [NSRange] = [] { didSet { if matches != oldValue { needsDisplay = true } } }
    var atEnd = true { didSet { if atEnd != oldValue { needsDisplay = true } } }
    var leastDigits = 3 { didSet { fitGutter() } }
    private(set) var attributes: [NSAttributedString.Key: Any] = [:]
    private var style: Style?
    private var gutter: CGFloat = 0
    private var margin: CGFloat = 0
    private var baseline: CGFloat = 0
    private var rowColor = NSColor.clear
    private var matchColor = NSColor.clear

    var length: Int { textStorage?.length ?? 0 }
    override var textContainerOrigin: NSPoint { NSPoint(x: gutter + numberGap, y: textContainerInset.height) }

    override var firstNumber: Int? {
        didSet { if firstNumber != oldValue { fitGutter(); needsDisplay = true } }
    }

    var wraps = true {
        didSet {
            guard wraps != oldValue, let textContainer else { return }
            textContainer.widthTracksTextView = wraps
            enclosingScrollView?.hasHorizontalScroller = !wraps
            if wraps { setFrameSize(NSSize(width: enclosingScrollView?.contentSize.width ?? frame.width, height: frame.height)) }
            textContainer.size.width = wraps ? frame.width - 2 * textContainerInset.width : CGFloat(Int32.max)
            widen()
        }
    }

    static func make() -> (NSScrollView, DocumentTextView) {
        let (scroll, view) = (OverlayScrollView(), DocumentTextView())
        view.layoutManager?.delegate = view
        view.isEditable = false
        view.isContinuousSpellCheckingEnabled = false
        view.isAutomaticTextCompletionEnabled = false
        view.inlinePredictionType = .no
        view.smartInsertDeleteEnabled = false
        view.selectedTextAttributes = [.backgroundColor: NSColor.selectedTextBackgroundColor]
        view.setAccessibilityIdentifier("document-text")
        scroll.hasVerticalScroller = true
        scroll.documentView = view
        scroll.contentView.postsBoundsChangedNotifications = true
        return (scroll, view)
    }

    func apply(_ style: Style) {
        guard style != self.style else { return }
        self.style = style
        let theme = style.theme
        TerminalFonts.register()
        let font = TerminalFont(family: style.family, size: style.size, scale: 2).font(bold: false, italic: false) as NSFont
        let paragraph = NSMutableParagraphStyle()
        paragraph.minimumLineHeight = (style.size * 1.5).rounded()
        paragraph.maximumLineHeight = paragraph.minimumLineHeight
        baseline = ((paragraph.minimumLineHeight + font.ascender + font.descender) / 2).rounded()
        attributes = [.font: font, .foregroundColor: TerminalPalette.foreground, .paragraphStyle: paragraph]
        typingAttributes = attributes
        textStorage?.setAttributes(attributes, range: NSRange(location: 0, length: length))
        insertionPointColor = TerminalPalette.foreground
        backgroundColor = theme.nsColor(.terminal)
        rowColor = NSColor.white.withAlphaComponent(0.045)
        matchColor = theme.nsColor(.statusWarn).withAlphaComponent(0.32)
        numberFont = NSFont.monospacedDigitSystemFont(ofSize: CGFloat(theme.metrics.caption), weight: .regular)
        numberColor = theme.nsColor(.textDisabled)
        numberGap = theme.spacing(1)
        margin = theme.spacing(2)
        textContainerInset.height = theme.spacing(1)
        fitGutter()
        enclosingScrollView?.backgroundColor = backgroundColor
        enclosingScrollView?.styleOverlayScrollers(theme)
    }

    func fitGutter() {
        guard let style, let numberFont else { return }
        let digits = max(leastDigits, String((firstNumber ?? 1) + starts.count).count)
        let width = ("0" as NSString).size(withAttributes: [.font: numberFont]).width * CGFloat(digits)
        let gutter = max(CGFloat(style.theme.metrics.h44), (width + margin).rounded(.up))
        guard gutter != self.gutter || textContainerInset.width == 0 else { return }
        self.gutter = gutter
        textContainerInset.width = (gutter + numberGap + margin) / 2
        invalidateTextContainerOrigin()
    }

    override func edited(line: Int) {
        version += 1
        touched = min(touched ?? line, line)
    }

    override func numberTop(_ height: CGFloat, in row: NSRect) -> CGFloat {
        row.minY + baseline - (numberFont?.ascender ?? 0).rounded()
    }

    func layoutManager(
        _ manager: NSLayoutManager, shouldSetLineFragmentRect rect: UnsafeMutablePointer<NSRect>,
        lineFragmentUsedRect used: UnsafeMutablePointer<NSRect>, baselineOffset: UnsafeMutablePointer<CGFloat>,
        in container: NSTextContainer, forGlyphRange range: NSRange
    ) -> Bool {
        baselineOffset.pointee = baseline
        return true
    }

    override func setSelectedRanges(_ ranges: [NSValue], affinity: NSSelectionAffinity, stillSelecting: Bool) {
        super.setSelectedRanges(ranges, affinity: affinity, stillSelecting: stillSelecting)
        needsDisplay = true
    }

    override func drawBackground(in rect: NSRect) {
        super.drawBackground(in: rect)
        guard let manager = layoutManager, let container = textContainer else { return }
        let origin = textContainerOrigin
        if open, atEnd, let firstNumber {
            let row = manager.extraLineFragmentRect.offsetBy(dx: 0, dy: origin.y)
            if row.intersects(rect) { drawNumber(firstNumber + starts.count, in: row) }
        }
        guard length > 0 else { return }
        let area = rect.offsetBy(dx: -origin.x, dy: -origin.y)
        let glyphs = manager.glyphRange(forBoundingRect: area, in: container)
        let shown = manager.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
        if isEditable, selectedRange().length == 0 {
            let line = line(at: selectedRange().location)
            let current = NSIntersectionRange(line, shown)
            rowColor.setFill()
            if current.length > 0 {
                let glyphs = manager.glyphRange(forCharacterRange: current, actualCharacterRange: nil)
                manager.enumerateLineFragments(forGlyphRange: glyphs) { row, _, _, _, _ in self.fill(row, from: origin) }
            } else if line.length == 0 {
                fill(manager.extraLineFragmentRect, from: origin)
            }
        }
        matchColor.setFill()
        var low = matches.partition { $0.upperBound > shown.location }
        while low < matches.count, matches[low].location < shown.upperBound {
            let glyphs = manager.glyphRange(forCharacterRange: matches[low], actualCharacterRange: nil)
            manager.enumerateEnclosingRects(
                forGlyphRange: glyphs, withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0), in: container
            ) { rect, _ in rect.offsetBy(dx: origin.x, dy: origin.y).fill(using: .sourceOver) }
            low += 1
        }
    }

    private func fill(_ row: NSRect, from origin: NSPoint) {
        let start = origin.x + (textContainer?.lineFragmentPadding ?? 0)
        NSRect(x: start, y: row.minY + origin.y, width: visibleRect.maxX - margin - start, height: row.height).fill(using: .sourceOver)
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let selected = selectedRange().length > 0
        showActions([
            .choice(title: L("ui-menu-cut"), checked: false, enabled: selected && isEditable) { [weak self] in self?.cut(nil) },
            .choice(title: L("ui-menu-copy"), checked: false, enabled: selected) { [weak self] in self?.copy(nil) },
            .choice(title: L("ui-menu-paste"), checked: false, enabled: isEditable) { [weak self] in self?.paste(nil) },
            .choice(title: L("ui-menu-select-all"), checked: false) { [weak self] in self?.selectAll(nil) },
        ], title: L("ui-menu-edit"), at: event.locationInWindow)
        return nil
    }

    func line(at offset: Int) -> NSRange {
        let index = lineIndex(at: offset)
        let start = index < starts.count ? starts[index] : length
        return NSRange(location: start, length: (index + 1 < starts.count ? starts[index + 1] : length) - start)
    }

    func lineIndex(at offset: Int) -> Int {
        open && offset == length ? starts.count : number(at: offset) - 1
    }

    var shown: NSRange {
        guard let layoutManager, let textContainer else { return NSRange() }
        let area = visibleRect.offsetBy(dx: -textContainerOrigin.x, dy: -textContainerOrigin.y)
        return layoutManager.characterRange(forGlyphRange: layoutManager.glyphRange(forBoundingRect: area, in: textContainer), actualGlyphRange: nil)
    }

    var shownLines: Range<Int> {
        guard length > 0 else { return 0..<0 }
        let shown = shown
        return number(at: shown.location) - 1..<max(number(at: shown.upperBound), number(at: shown.location))
    }

    var top: (character: Int, offset: CGFloat) {
        guard let layoutManager, let textContainer, length > 0 else { return (0, 0) }
        let glyph = layoutManager.glyphIndex(for: NSPoint(x: 0, y: visibleRect.minY - textContainerOrigin.y), in: textContainer)
        return (layoutManager.characterIndexForGlyph(at: glyph), row(of: glyph).minY - visibleRect.minY)
    }

    private func row(of glyph: Int) -> NSRect {
        layoutManager!.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil).offsetBy(dx: 0, dy: textContainerOrigin.y)
    }

    func scroll(to character: Int, offset: CGFloat) {
        guard let layoutManager, length > 0 else { return }
        let glyph = layoutManager.glyphIndexForCharacter(at: max(0, min(character, length - 1)))
        for _ in 0..<3 {
            let y = row(of: glyph).minY - offset
            scroll(NSPoint(x: visibleRect.minX, y: max(y, 0)))
            _ = shownLines
            if row(of: glyph).minY - offset == y { break }
        }
    }

    func reveal(_ range: NSRange) {
        setSelectedRange(range)
        guard let layoutManager, length > 0 else { return }
        let glyph = layoutManager.glyphIndexForCharacter(at: min(range.location, length - 1))
        let (row, shown) = (row(of: glyph), visibleRect)
        if row.minY < shown.minY + 2 * row.height || row.maxY > shown.maxY - 2 * row.height {
            scroll(to: range.location, offset: (shown.height / 3).rounded())
        }
        if !wraps { scrollRangeToVisible(range) }
    }

    func widen() {
        guard !wraps, let layoutManager, let textContainer else { return }
        var width = enclosingScrollView?.contentSize.width ?? 0
        let area = NSRect(x: 0, y: visibleRect.minY - textContainerOrigin.y, width: textContainer.size.width, height: visibleRect.height)
        layoutManager.enumerateLineFragments(forGlyphRange: layoutManager.glyphRange(forBoundingRect: area, in: textContainer)) { _, used, _, _, _ in
            width = max(width, used.maxX + self.textContainerOrigin.x + self.margin)
        }
        if width > frame.width { setFrameSize(NSSize(width: width, height: frame.height)) }
    }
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

struct DocumentTextArea: NSViewRepresentable {
    let model: DocumentModel
    let style: DocumentTextView.Style
    let label: String

    final class Holder: NSView {
        var model: DocumentModel?

        override func layout() {
            super.layout()
            guard let model, !bounds.isEmpty, model.scroll.frame != bounds else { return }
            model.scroll.frame = bounds
            model.scrolled()
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let window, window.firstResponder === window { window.makeFirstResponder(model?.view) }
        }
    }

    func makeNSView(context: Context) -> Holder {
        let holder = Holder()
        holder.model = model
        holder.addSubview(model.scroll)
        return holder
    }

    func updateNSView(_ holder: Holder, context: Context) {
        model.view.apply(style)
        model.view.setAccessibilityLabel(label)
    }
}
