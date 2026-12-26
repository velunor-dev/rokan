// Shape borrowed frame rows on the main thread. Raw pointers must not escape. RowLayout is @unchecked Sendable
// because worker threads only read immutable fonts, colors, glyphs, positions and geometry. Coordinates are points
// from the row's bottom left. The core has already resolved palette, dim and inverse colors.
//
// Shape compatible cells together for ligatures, keeping combining marks with their base. Map UTF-16 indices
// back to owning cells for the block cursor. Anchor visual offsets to each cluster on the grid so proportional
// advances and right-to-left runs cannot move text between cells. Only isolated wide and fallback shapes are
// independent of neighbors and cacheable. Printable ASCII assumes coverage in the terminal font.
// shortcut: a ZWJ emoji sequence is drawn as its separate parts, because the core stores it as several cells; joining
// it needs a grapheme model change in the core.
import AppKit
import CoreText
import RokanKit
import rokan_appFFI

struct Fill {
    let rect: CGRect
    let color: CGColor
}

struct GlyphRun {
    let font: CTFont
    let color: CGColor
    let glyphs: [CGGlyph]
    let positions: [CGPoint]
    let cols: [Int]
}

public struct RowLayout: @unchecked Sendable {
    public let text: String
    let scale: CGFloat
    let background: CGColor
    let fills: [Fill]
    let runs: [GlyphRun]
    let decorations: [Fill]

    func runs(owning cols: Range<Int>, shift: CGFloat, color: CGColor) -> [GlyphRun] {
        runs.compactMap { run in
            let kept = run.cols.indices.filter { cols.contains(run.cols[$0]) }
            guard !kept.isEmpty else { return nil }
            return GlyphRun(
                font: run.font, color: color, glyphs: kept.map { run.glyphs[$0] },
                positions: kept.map { CGPoint(x: run.positions[$0].x - shift, y: run.positions[$0].y) }, cols: kept.map { run.cols[$0] }
            )
        }
    }
}

@MainActor public struct RowLayouter {
    fileprivate struct Shape {
        let font: CTFont
        let glyphs: [CGGlyph]
        let positions: [CGPoint]
    }

    fileprivate struct ClusterKey: Hashable {
        let text: String
        let style: Int
        let span: Int
    }

    final class Clusters {
        static let limit = 1024
        fileprivate var shapes: [ClusterKey: [Shape]] = [:]

        var count: Int { shapes.count }
    }

    private struct Segment {
        var chars: [UniChar] = []
        var owners: [Int] = []
        var starts: [Bool] = []
        let style: Int
        let attributes: UInt32
        let fg: UInt32

        mutating func append(_ text: String, col: Int) {
            let units = Array(text.utf16)
            owners.append(contentsOf: repeatElement(col, count: units.count))
            starts.append(true)
            starts.append(contentsOf: repeatElement(false, count: units.count - 1))
            chars.append(contentsOf: units)
        }
    }

    private struct Runs {
        var runs: [GlyphRun] = []
        private var font: CTFont?
        private var color: CGColor?
        private var glyphs: [CGGlyph] = []
        private var positions: [CGPoint] = []
        private var cols: [Int] = []

        mutating func add(_ font: CTFont, _ color: CGColor, _ glyph: CGGlyph, _ position: CGPoint, col: Int) {
            if let current = self.font, !(CFEqual(current, font) && self.color === color) { flush() }
            self.font = font
            self.color = color
            glyphs.append(glyph)
            positions.append(position)
            cols.append(col)
        }

        mutating func flush() {
            if let font, let color, !glyphs.isEmpty {
                runs.append(GlyphRun(font: font, color: color, glyphs: glyphs, positions: positions, cols: cols))
            }
            glyphs.removeAll()
            positions.removeAll()
            cols.removeAll()
        }
    }

    private static let styleFlags = ROKAN_CELL_BOLD | ROKAN_CELL_ITALIC
    private static let layoutFlags = ROKAN_CELL_WIDE | ROKAN_CELL_WIDE_SPACER | ROKAN_CELL_LEADING_WIDE_SPACER | ROKAN_CELL_HIDDEN
    private static let underlines = ROKAN_CELL_UNDERLINE | ROKAN_CELL_DOUBLE_UNDERLINE | ROKAN_CELL_UNDERCURL
        | ROKAN_CELL_DOTTED_UNDERLINE | ROKAN_CELL_DASHED_UNDERLINE

    private let font: TerminalFont
    private let colors: ColorCache
    private let selection: CGColor
    private let match: CGColor
    private let focused: CGColor
    let clusters = Clusters()

    public init(font: TerminalFont, colors: ColorCache, theme: Theme) {
        self.font = font
        self.colors = colors
        selection = colors.color(.selectionRow, theme: theme)
        match = colors.color(.statusWarn, theme: theme, alpha: 0.35)
        focused = colors.color(.statusWarn, theme: theme)
    }

    public func layout(frame: UnsafePointer<RokanFrame>, row: Int) -> RowLayout {
        let f = frame.pointee
        let cells = UnsafeBufferPointer(start: f.cells + row * Int(f.cols), count: Int(f.cols))
        let background = colors.color(f.background)
        let fills = spans(cells) { cell in
            let color = cell.flags & ROKAN_CELL_SELECTED != 0 ? selection : colors.color(cell.bg)
            return color === background ? nil : color
        } + spans(cells) { cell in
            cell.flags & ROKAN_CELL_SEARCH_FOCUSED != 0 ? focused : cell.flags & ROKAN_CELL_SEARCH_MATCH != 0 ? match : nil
        }
        return RowLayout(
            text: text(f, cells), scale: font.scale, background: background, fills: fills, runs: glyphs(f, cells),
            decorations: decorations(f, cells)
        )
    }

    private func foreground(_ f: RokanFrame, _ cell: RokanCell) -> UInt32 {
        cell.flags & ROKAN_CELL_SEARCH_FOCUSED != 0 ? f.background : cell.fg
    }

    private func zerowidth(_ f: RokanFrame, _ cell: RokanCell) -> String? {
        guard cell.extra != 0 else { return nil }
        let extra = f.extras[Int(cell.extra) - 1]
        guard extra.zerowidth_len != 0 else { return nil }
        return String(decoding: UnsafeBufferPointer(start: f.strings + Int(extra.zerowidth_offset), count: Int(extra.zerowidth_len)), as: UTF8.self)
    }

    private func cluster(_ f: RokanFrame, _ cell: RokanCell) -> String {
        var text = String(Character(Unicode.Scalar(cell.ch) ?? "\u{FFFD}"))
        if let zerowidth = zerowidth(f, cell) { text += zerowidth }
        return text
    }

    private func text(_ f: RokanFrame, _ cells: UnsafeBufferPointer<RokanCell>) -> String {
        var text = ""
        for cell in cells where cell.flags & ROKAN_CELL_WIDE_SPACER == 0 {
            text += cell.ch == 0 || cell.flags & ROKAN_CELL_HIDDEN != 0 ? " " : cluster(f, cell)
        }
        while text.last == " " { text.removeLast() }
        return text
    }

    private func spans(_ cells: UnsafeBufferPointer<RokanCell>, _ color: (RokanCell) -> CGColor?) -> [Fill] {
        var fills: [Fill] = []
        var start = 0
        var current: CGColor?
        for col in 0...cells.count {
            let next = col < cells.count ? color(cells[col]) : nil
            guard next !== current else { continue }
            if let current {
                fills.append(Fill(rect: rect(start, col - start, y: 0, height: font.cellHeight), color: current))
            }
            start = col
            current = next
        }
        return fills
    }

    private func rect(_ col: Int, _ span: Int, y: CGFloat, height: CGFloat) -> CGRect {
        CGRect(x: CGFloat(col) * font.cellWidth, y: y, width: CGFloat(span) * font.cellWidth, height: height)
    }

    private func glyphs(_ f: RokanFrame, _ cells: UnsafeBufferPointer<RokanCell>) -> [GlyphRun] {
        var runs = Runs()
        var segment: Segment?
        var blanks: [Int] = []
        let end = { (segment: inout Segment?, blanks: inout [Int], runs: inout Runs) in
            segment.map { shape($0, into: &runs) }
            segment = nil
            blanks.removeAll()
        }
        for (col, cell) in cells.enumerated() {
            let zerowidth = zerowidth(f, cell)
            let skipped = cell.flags & (ROKAN_CELL_WIDE_SPACER | ROKAN_CELL_LEADING_WIDE_SPACER | ROKAN_CELL_HIDDEN) != 0
            if skipped {
                end(&segment, &blanks, &runs)
                continue
            }
            let attributes = cell.flags & ~Self.layoutFlags
            if (cell.ch == 0 || cell.ch == 0x20) && zerowidth == nil {
                if let current = segment, current.attributes != attributes { end(&segment, &blanks, &runs) }
                if segment != nil { blanks.append(col) }
                continue
            }
            let fg = foreground(f, cell)
            let style = Int(cell.flags & Self.styleFlags)
            let text = cluster(f, cell)
            let base = font.font(bold: style & Int(ROKAN_CELL_BOLD) != 0, italic: style & Int(ROKAN_CELL_ITALIC) != 0)
            let ascii = (0x21...0x7E).contains(cell.ch) && zerowidth == nil
            if cell.flags & ROKAN_CELL_WIDE != 0 || !(ascii || covers(base, text)) {
                end(&segment, &blanks, &runs)
                alone(text, col: col, style: style, span: cell.flags & ROKAN_CELL_WIDE != 0 ? 2 : 1, color: colors.color(fg), into: &runs)
                continue
            }
            if let current = segment, current.attributes != attributes || current.fg != fg {
                end(&segment, &blanks, &runs)
            }
            var next = segment ?? Segment(style: style, attributes: attributes, fg: fg)
            for blank in blanks { next.append(" ", col: blank) }
            blanks.removeAll()
            next.append(text, col: col)
            segment = next
        }
        end(&segment, &blanks, &runs)
        runs.flush()
        return runs.runs
    }

    private func covers(_ base: CTFont, _ text: String) -> Bool {
        var chars = Array(text.utf16)
        var glyphs = [CGGlyph](repeating: 0, count: chars.count)
        return CTFontGetGlyphsForCharacters(base, &chars, &glyphs, chars.count)
    }

    private func line(_ text: CFString, style: Int) -> CTLine {
        let base = font.font(bold: style & Int(ROKAN_CELL_BOLD) != 0, italic: style & Int(ROKAN_CELL_ITALIC) != 0)
        return CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, text, [kCTFontAttributeName: base] as CFDictionary))
    }

    private func shapes(_ line: CTLine) -> [(Shape, [CFIndex])] {
        (CTLineGetGlyphRuns(line) as! [CTRun]).map { run in
            let count = CTRunGetGlyphCount(run)
            var glyphs = [CGGlyph](repeating: 0, count: count)
            var positions = [CGPoint](repeating: .zero, count: count)
            var indices = [CFIndex](repeating: 0, count: count)
            CTRunGetGlyphs(run, CFRange(), &glyphs)
            CTRunGetPositions(run, CFRange(), &positions)
            CTRunGetStringIndices(run, CFRange(), &indices)
            let font = (CTRunGetAttributes(run) as NSDictionary)[kCTFontAttributeName] as! CTFont
            return (Shape(font: font, glyphs: glyphs, positions: positions), indices)
        }
    }

    private func shape(_ segment: Segment, into runs: inout Runs) {
        let text = CFStringCreateWithCharacters(nil, segment.chars, segment.chars.count)!
        let shaped = shapes(line(text, style: segment.style))
        let first = segment.owners[0]
        let count = segment.owners[segment.owners.count - 1] - first + 1
        var origins = [CGFloat](repeating: .infinity, count: count)
        var fallbacks = origins
        for (shape, indices) in shaped {
            for (i, index) in indices.enumerated() {
                let cell = segment.owners[index] - first
                if segment.starts[index] {
                    origins[cell] = min(origins[cell], shape.positions[i].x)
                } else {
                    fallbacks[cell] = min(fallbacks[cell], shape.positions[i].x)
                }
            }
        }
        let color = colors.color(segment.fg)
        for (shape, indices) in shaped {
            for (i, glyph) in shape.glyphs.enumerated() {
                let col = segment.owners[indices[i]]
                let origin = origins[col - first].isFinite ? origins[col - first] : fallbacks[col - first]
                let x = CGFloat(col) * font.cellWidth + shape.positions[i].x - origin
                runs.add(shape.font, color, glyph, CGPoint(x: x, y: font.baseline + shape.positions[i].y), col: col)
            }
        }
    }

    private func alone(_ text: String, col: Int, style: Int, span: Int, color: CGColor, into runs: inout Runs) {
        let key = ClusterKey(text: text, style: style, span: span)
        let shaped: [Shape]
        if let hit = clusters.shapes[key] {
            shaped = hit
        } else {
            if clusters.shapes.count >= Clusters.limit { clusters.shapes.removeAll(keepingCapacity: true) }
            shaped = fitted(text, style: style, span: span)
            clusters.shapes[key] = shaped
        }
        let x = CGFloat(col) * font.cellWidth
        for shape in shaped {
            for (glyph, position) in zip(shape.glyphs, shape.positions) {
                runs.add(shape.font, color, glyph, CGPoint(x: x + position.x, y: position.y), col: col)
            }
        }
    }

    private func fitted(_ text: String, style: Int, span: Int) -> [Shape] {
        let line = line(text as CFString, style: style)
        let width = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
        let room = font.cellWidth * CGFloat(span)
        let fit = width > room ? room / width : 1
        let center = span == 2 && fit == 1 ? (room - width) / 2 : 0
        let lift = (font.cellHeight - font.cellHeight * fit) / 2
        return shapes(line).map { shape, _ in
            Shape(
                font: fit < 1 ? CTFontCreateCopyWithAttributes(shape.font, CTFontGetSize(shape.font) * fit, nil, nil) : shape.font,
                glyphs: shape.glyphs,
                positions: shape.positions.map { CGPoint(x: $0.x * fit + center, y: font.baseline + $0.y * fit + lift) }
            )
        }
    }

    private func decorations(_ f: RokanFrame, _ cells: UnsafeBufferPointer<RokanCell>) -> [Fill] {
        let line = font.lineWidth
        let under = font.underlineY
        var fills: [Fill] = []
        for (col, cell) in cells.enumerated() where cell.flags & (Self.underlines | ROKAN_CELL_STRIKEOUT) != 0 {
            guard cell.flags & ROKAN_CELL_WIDE_SPACER == 0 else { continue }
            let fg = foreground(f, cell)
            let span = cell.flags & ROKAN_CELL_WIDE != 0 ? 2 : 1
            let x = CGFloat(col) * font.cellWidth
            let width = CGFloat(span) * font.cellWidth
            let custom = cell.extra == 0 ? ROKAN_COLOR_FOLLOW_FOREGROUND : f.extras[Int(cell.extra) - 1].underline_color
            let color = colors.color(custom == ROKAN_COLOR_FOLLOW_FOREGROUND ? fg : custom)
            let add = { (rect: CGRect) in fills.append(Fill(rect: rect, color: color)) }
            if cell.flags & ROKAN_CELL_DOUBLE_UNDERLINE != 0 {
                let low = max(0, under - line * 2)
                add(CGRect(x: x, y: low, width: width, height: line))
                add(CGRect(x: x, y: max(under, low + line * 2), width: width, height: line))
            } else if cell.flags & ROKAN_CELL_UNDERCURL != 0 {
                let step = 1 / font.scale
                let wave = font.cellWidth
                for i in 0..<Int((width / step).rounded()) {
                    let dx = CGFloat(i) * step
                    let dy = ((sin(dx / wave * 2 * .pi) * line) * font.scale).rounded() / font.scale
                    add(CGRect(x: x + dx, y: max(0, under + dy), width: step, height: line))
                }
            } else if cell.flags & ROKAN_CELL_DOTTED_UNDERLINE != 0 {
                for dx in stride(from: 0, to: width, by: line * 2) {
                    add(CGRect(x: x + dx, y: under, width: line, height: line))
                }
            } else if cell.flags & ROKAN_CELL_DASHED_UNDERLINE != 0 {
                for unit in 0..<span {
                    add(CGRect(x: x + CGFloat(unit) * font.cellWidth + font.cellWidth * 0.15, y: under, width: font.cellWidth * 0.7, height: line))
                }
            } else if cell.flags & ROKAN_CELL_UNDERLINE != 0 {
                add(CGRect(x: x, y: under, width: width, height: line))
            }
            if cell.flags & ROKAN_CELL_STRIKEOUT != 0 {
                fills.append(Fill(rect: CGRect(x: x, y: font.strikeY, width: width, height: line), color: colors.color(fg)))
            }
        }
        return fills
    }
}
