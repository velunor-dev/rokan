// End-to-end tests of terminal text shaping and rasterization on mock frames.
// Courier New covers Hebrew. Apple Chancery shapes quotes across spaces, exposing incorrect segment joins.
// Compare ligatures against individually shaped characters. The Ethiopic sample barely exceeds one cell.
// Glyphs placed without shaping are compared with the same rows shaped run by run, which the layouter still does for
// other fonts. Cursor addressing starts every sample on its own row or column, so none of them wraps.
import CoreText
import Foundation
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
import Testing

@MainActor struct RendererTests {
    private func scene(
        _ bytes: String, cols: UInt16? = nil, rows: UInt16? = nil, family: String = "JetBrains Mono",
        space: CGColorSpace = RowScene.srgb, scale: CGFloat = 2
    ) async throws -> RowScene {
        let fixture = try await Fixture.make(Fixture.populated)
        return try await RowScene.make(Data(bytes.utf8), fixture: fixture, cols: cols, rows: rows, family: family, space: space, scale: scale)
    }

    private func shaped(_ text: String, _ font: CTFont) -> [CGGlyph] {
        let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, text as CFString, [kCTFontAttributeName: font] as CFDictionary))
        return (CTLineGetGlyphRuns(line) as! [CTRun]).flatMap { run in
            var glyphs = [CGGlyph](repeating: 0, count: CTRunGetGlyphCount(run))
            CTRunGetGlyphs(run, CFRange(), &glyphs)
            return glyphs
        }
    }

    private struct Placed: Equatable {
        let font: String
        let size: CGFloat
        let color: CGColor
        let glyph: CGGlyph
        let col: Int
        let x: Int
        let y: Int
    }

    private func placed(_ layout: RowLayout) -> [Placed] {
        layout.runs.flatMap { run in
            run.glyphs.indices.map { i in
                Placed(
                    font: CTFontCopyPostScriptName(run.font) as String, size: CTFontGetSize(run.font), color: run.color,
                    glyph: run.glyphs[i], col: run.cols[i],
                    x: Int((run.positions[i].x * 1000).rounded()), y: Int((run.positions[i].y * 1000).rounded())
                )
            }
        }
    }

    private func expectSameAsWholeRuns(_ samples: [String], cols: Int, width: Int, style: String = "0") async throws {
        let perRow = cols / width
        let rows = (samples.count + perRow - 1) / perRow
        let feed = samples.enumerated().map { "\u{1b}[\($0 / perRow + 1);\($0 % perRow * width + 1)H\u{1b}[0;\(style)m\($1)" }.joined()
        let scene = try await scene(feed, cols: UInt16(cols), rows: UInt16(rows))
        defer { scene.fixture.model.shutdown() }
        var whole = scene.layouter
        #expect(!whole.whole)
        whole.whole = true
        for row in 0..<rows {
            let (new, old) = scene.handle.withFrame { (scene.layouter.layout(frame: $0, row: row), whole.layout(frame: $0, row: row)) }!
            #expect(!old.runs.isEmpty && placed(new) == placed(old), "style \(style): \(old.text)")
        }
    }

    @Test(arguments: ["0", "1", "3", "1;3"])
    func placedGlyphsMatchWholeRuns(_ style: String) async throws {
        let samples = [
            "plain Text 0123 fi ffi www 0xFF \u{1b}[31mab\u{1b}[32mcd\u{1b}[34me",
            "-> => != == === !== := :: <= <- <-- <-> <=> && || |> // /* */ ## ... ?? </ /> <!-- --- [| |] ~~> x->y a!=b",
            "\u{1b}[31m-\u{1b}[32m> \u{1b}[31m!\u{1b}[33m= \u{1b}[34m:\u{1b}[35m= A\u{1b}[31m:\u{1b}[32mB \u{1b}[31ma->\u{1b}[32mb",
            "/\\ /\\  \\/ ./\\ /\\. a/\\ /\\b \u{1b}[31m/\\\u{1b}[32m \\/ /usr / bin C:\\x",
            "<-1> <-12> x<-1 a<-9b <-a> <- >",
            "12:34:56 A:B a:b x:1 A: :B \u{C9}:\u{C9} http://a::b/c?d=e&&f A` A`b `a` 0`1 `` ``` key: value",
            "\u{4E2D}\u{6587}->\u{FF0C}abc\u{65E5}\u{672C} \u{D55C}\u{AD6D} \u{FF21}:\u{FF22}",
            "\u{1F600}!=\u{26A0}\u{FE0F} \u{26A0} \u{2713} \u{1F1E8}\u{1F1F3} \u{2192}->",
            "e\u{301}-> x\u{301}y a\u{308}:B \u{1200}->\u{0915}\u{093F}",
            "\u{5E9}\u{5DC}\u{5D5}\u{5DD} (abc) -> [\u{5E9}] 12:34",
            "\u{645}\u{631}\u{62D}\u{628}\u{627} (abc) \u{644}\u{627} -> 123",
            "\u{E9}\u{D7}\u{DF} A\u{DF} \u{3A3}\u{384} \u{384}\u{384} \u{44F}\u{2502}\u{2588}\u{250C}\u{2500}\u{28FF}",
            "\u{1b}[4mun->der\u{1b}[24m<-\u{1b}[9mst!=ruck\u{1b}[29m \u{1b}[7minv=>erse\u{1b}[27m \u{1b}[8m->\u{1b}[28m",
        ]
        try await expectSameAsWholeRuns(samples, cols: 120, width: 120, style: style)
    }

    @Test(arguments: ["0", "1", "3", "1;3"])
    func symbolsMatchWholeRunsInEveryContext(_ style: String) async throws {
        let symbols = (0x21...0x7E).map { Character(Unicode.Scalar($0)) }.filter { !$0.isLetter && !$0.isNumber }
        var samples = symbols.flatMap { a in symbols.map { "\(a)\($0)" } } + symbols.map(String.init)
        samples = ["a", "A", "0", " "].flatMap { before in ["b", "F", "9", " "].flatMap { after in samples.map { before + $0 + after } } }
        try await expectSameAsWholeRuns(samples, cols: 500, width: 5, style: style)
    }

    @Test func charactersThatStandAloneMatchWholeRuns() async throws {
        let characters = (UInt16(0xA0)...0x28FF).filter(RowLayouter.standsAlone).map { Character(Unicode.Scalar($0)!) }
        let samples = characters.map { "\($0)\($0)A\($0)a\($0)0\($0)-\($0)/\($0) \($0) " }
        try await expectSameAsWholeRuns(samples, cols: 480, width: 16)
    }

    @Test func onlyJoinedSymbolsAreShapedAndOncePerStyle() async throws {
        let scene = try await scene("ab \u{1b}[31mcd\u{1b}[1mef\r\n\u{1b}[0ma->b \u{1b}[31m->\u{1b}[32m->\r\n\u{1b}[1mx->y->")
        defer { scene.fixture.model.shutdown() }
        for (row, count) in [(0, 0), (1, 1), (2, 2), (1, 2)] {
            _ = scene.layout(row: row)
            #expect(scene.layouter.clusters.count == count)
        }
    }

    @Test func otherSizesAndFontsKeepTheirOwnGlyphs() async throws {
        let scene = try await scene("ab->\u{1b}[31mab \u{1b}[1mab->")
        defer { scene.fixture.model.shutdown() }
        for (family, size) in [("JetBrains Mono", CGFloat(13)), ("JetBrains Mono", 20), ("Courier New", 13), ("JetBrains Mono", 13)] {
            let font = TerminalFont(family: family, size: size, scale: 2)
            let layouter = RowLayouter(font: font, colors: ColorCache(colorSpace: RowScene.srgb), theme: scene.theme)
            #expect(layouter.whole != (family == "JetBrains Mono"))
            let layout = scene.handle.withFrame { layouter.layout(frame: $0, row: 0) }!
            let glyphs = placed(layout)
            let names = [false, true].map { CTFontCopyPostScriptName(font.font(bold: $0, italic: false)) as String }
            #expect(Set(glyphs.map(\.font)) == Set(names) && glyphs.allSatisfy { $0.size == size })
            #expect(glyphs.allSatisfy { $0.x == Int((CGFloat($0.col) * font.cellWidth * 1000).rounded()) })
        }
    }

    @Test func fontMetricsPixelAligned() {
        TerminalFonts.register()
        TerminalFonts.register()
        let font = TerminalFont(family: "JetBrains Mono", size: 13, scale: 2)
        #expect(font.family == "JetBrains Mono")
        #expect(font.cellWidth * 2 == (font.cellWidth * 2).rounded())
        #expect(font.cellHeight * 2 == (font.cellHeight * 2).rounded())
        #expect(font.cellWidth > 0 && font.cellHeight > font.cellWidth)
        #expect(font.ascent > 0 && font.ascent < font.cellHeight)
    }

    @Test func fontFallback() {
        TerminalFonts.register()
        #expect(TerminalFont(family: "No Such Font", size: 13, scale: 2).family == "JetBrains Mono")
    }

    @Test func truecolorBackground() async throws {
        let scene = try await scene("\u{1b}[48;2;10;200;30m  \u{1b}[0m")
        defer { scene.fixture.model.shutdown() }
        let bitmap = scene.bitmap()
        let x = scene.pixels(0).lowerBound + scene.pixels(0).count / 2
        #expect(close(bitmap.rgb(x, bitmap.height / 2), [10, 200, 30], 2))
    }

    @Test(arguments: ["kCGColorSpaceExtendedSRGB", "kCGColorSpaceExtendedLinearDisplayP3"])
    func extendedScreenSpace(_ name: String) async throws {
        let space = RowRenderer.space(for: CGColorSpace(name: name as CFString))
        let scene = try await scene("\u{1b}[48;2;10;200;30m  \u{1b}[0m", space: space)
        defer { scene.fixture.model.shutdown() }
        let image = try #require(RowRenderer.render([scene.layout()], width: scene.width, height: scene.height, colorSpace: space))
        let bitmap = Bitmap(image[0])
        let x = scene.pixels(0).lowerBound + scene.pixels(0).count / 2
        #expect(close(bitmap.rgb(x, bitmap.height / 2), [10, 200, 30], 2))
    }

    @Test func dimUsesFrameColor() async throws {
        let scene = try await scene("\u{1b}[2mx")
        defer { scene.fixture.model.shutdown() }
        let cell = scene.cell(0)
        #expect(cell.flags & ROKAN_CELL_DIM != 0)
        let bitmap = scene.bitmap()
        let background = rgb(cell.bg)
        let distance = { (color: [Int]) -> Int in zip(color, background).map { abs($0 - $1) }.reduce(0, +) }
        let colors = scene.pixels(0).flatMap { x in (0..<bitmap.height).map { bitmap.rgb(x, $0) } }
        let strongest = colors.max { distance($0) < distance($1) }!
        #expect(close(strongest, rgb(cell.fg), 10))
    }

    @Test func wideCharTakesTwoCells() async throws {
        let scene = try await scene("\u{4E2D}a")
        defer { scene.fixture.model.shutdown() }
        #expect(scene.cell(0).flags & ROKAN_CELL_WIDE != 0)
        let bitmap = scene.bitmap()
        let background = rgb(scene.cell(0).bg)
        let wide = inked(bitmap, background, columns: scene.pixels(0).lowerBound...scene.pixels(1).upperBound)
        let center = CGFloat(wide.first! + wide.last! + 1) / 2
        #expect(abs(center - scene.font.cellWidth * scene.font.scale) <= scene.font.cellWidth * scene.font.scale * 0.15)
        let a = inked(bitmap, background, columns: scene.pixels(2).lowerBound...scene.pixels(4).upperBound)
        #expect(!a.isEmpty && a.allSatisfy { scene.pixels(2).contains($0) })
        #expect(scene.layout().text == "\u{4E2D}a")
    }

    @Test func combiningMark() async throws {
        let scene = try await scene("e\u{301}")
        defer { scene.fixture.model.shutdown() }
        let layout = scene.layout()
        #expect(layout.text.unicodeScalars.map(\.value) == [0x65, 0x301])
        #expect(scene.cell(0).extra != 0)
        #expect(scene.cell(1).ch == 0 || scene.cell(1).ch == 0x20)
        let positions = layout.runs.flatMap(\.positions)
        #expect(!positions.isEmpty && positions.allSatisfy { $0.x < scene.font.cellWidth })
    }

    @Test func rightToLeftStaysInItsCells() async throws {
        let scene = try await scene("\u{5E9}\u{5DC}\u{5D5}\u{5DD}", family: "Courier New")
        defer { scene.fixture.model.shutdown() }
        #expect(scene.font.family == "Courier New")
        let bitmap = scene.bitmap()
        let background = rgb(scene.cell(0).bg)
        let ink = inked(bitmap, background, columns: 0...(bitmap.width - 1))
        #expect(!ink.isEmpty && ink.allSatisfy { $0 <= scene.pixels(3).upperBound })
        for col in 0...3 {
            #expect(!inked(bitmap, background, columns: scene.pixels(col)).isEmpty)
        }
        let layout = scene.layout()
        for col in 0...3 {
            let owned = layout.runs(owning: col..<(col + 1), shift: 0, color: layout.background).flatMap(\.positions)
            #expect(owned.count == 1 && owned.allSatisfy { abs($0.x - CGFloat(col) * scene.font.cellWidth) < scene.font.cellWidth / 2 })
        }
    }

    @Test func cellsOwnTheirGlyphs() async throws {
        let scene = try await scene("x\u{301}y\r\n\u{4E2D}a\r\n->")
        defer { scene.fixture.model.shutdown() }
        let owned = { (row: Int, cols: Range<Int>) in
            let layout = scene.layout(row: row)
            return layout.runs(owning: cols, shift: 0, color: layout.background).flatMap(\.glyphs)
        }
        let all = { (row: Int) in scene.layout(row: row).runs.flatMap(\.glyphs) }
        #expect(owned(0, 0..<1).count == 2)
        #expect(owned(0, 0..<1) + owned(0, 1..<2) == all(0))
        #expect(owned(1, 0..<2).count == 1)
        #expect(owned(1, 0..<2) + owned(1, 2..<3) == all(1))
        #expect(owned(2, 0..<1).count == 1 && owned(2, 1..<2).count == 1)
        #expect(owned(2, 0..<1) + owned(2, 1..<2) == all(2))
    }

    @Test func cachesAreBounded() async throws {
        let colors = ColorCache(colorSpace: RowScene.srgb)
        for rgb in 0..<UInt32(ColorCache.limit + 10) { _ = colors.color(rgb) }
        #expect(colors.colors.count <= ColorCache.limit)
        let wide = String((0..<(RowLayouter.Clusters.limit + 100)).map { Character(Unicode.Scalar(0x4E00 + UInt32($0))!) })
        let scene = try await scene(wide, cols: 80, rows: 40)
        defer { scene.fixture.model.shutdown() }
        _ = scene.handle.withFrame { frame in (0..<40).map { scene.layouter.layout(frame: frame, row: $0) } }
        #expect(scene.layouter.clusters.count <= RowLayouter.Clusters.limit)
        #expect(scene.layouter.clusters.count > 0)
    }

    @Test func selectionUsesTheme() async throws {
        let scene = try await scene("abc")
        defer { scene.fixture.model.shutdown() }
        rokan_term_select_start(scene.handle.raw, UInt8(ROKAN_SELECT_SIMPLE), 0, 0, UInt8(ROKAN_SIDE_LEFT))
        rokan_term_select_update(scene.handle.raw, 1, 0, UInt8(ROKAN_SIDE_RIGHT))
        #expect(scene.cell(0).flags & ROKAN_CELL_SELECTED != 0)
        #expect(scene.cell(2).flags & ROKAN_CELL_SELECTED == 0)
        let bitmap = scene.bitmap()
        let color = scene.theme.nsColor(.selectionRow).usingColorSpace(.sRGB)!
        let expected = [color.redComponent, color.greenComponent, color.blueComponent].map { Int(($0 * 255).rounded()) }
        #expect(close(bitmap.rgb(scene.pixels(0).lowerBound + 1, 1), expected, 2))
        #expect(!close(bitmap.rgb(scene.pixels(2).lowerBound + 1, 1), expected, 2))
    }

    @Test func emojiColorGlyph() async throws {
        let scene = try await scene("\u{1F600}")
        defer { scene.fixture.model.shutdown() }
        let bitmap = scene.bitmap()
        let saturated = (scene.pixels(0).lowerBound...scene.pixels(1).upperBound).contains { x in
            (0..<bitmap.height).contains { y in
                let c = bitmap.rgb(x, y)
                return c.max()! > 0 && Double(c.max()! - c.min()!) / Double(c.max()!) > 0.3
            }
        }
        #expect(saturated)
    }

    @Test func onlyPlainBackgroundsSharePixels() async throws {
        let scene = try await scene("\u{1b}[H\r\n\u{1b}[41m \u{1b}[0m\r\n\u{1b}[4m \u{1b}[0m\r\nx\r\n", cols: 10, rows: 5)
        defer { scene.fixture.model.shutdown() }
        let layouts = (0..<5).map { scene.layout(row: $0) }
        let images = try #require(RowRenderer.render(layouts, width: scene.width, height: scene.height, colorSpace: RowScene.srgb))
        #expect(images[0] === images[4])
        for index in 1...3 {
            #expect(Bitmap(images[index]).bytes != Bitmap(images[0]).bytes)
        }
    }

    @Test func rowsRenderInParallel() async throws {
        let lines = (0..<40).map { "row \($0) " + String(repeating: "=>", count: $0 % 7) + "\u{1b}[3\($0 % 8)m\u{4E2D}\($0)" }
        let scene = try await scene("\u{1b}[H" + lines.joined(separator: "\r\n"), cols: 80, rows: 40)
        defer { scene.fixture.model.shutdown() }
        let layouts = scene.handle.withFrame { frame in (0..<40).map { scene.layouter.layout(frame: frame, row: $0) } }!
        #expect(Set(layouts.map(\.text)).count == 40)
        let images = try #require(RowRenderer.render(layouts, width: scene.width, height: scene.height, colorSpace: RowScene.srgb))
        #expect(images.count == 40)
        for (index, layout) in layouts.enumerated() {
            let single = try #require(RowRenderer.render([layout], width: scene.width, height: scene.height, colorSpace: RowScene.srgb))[0]
            #expect(Bitmap(images[index]).bytes == Bitmap(single).bytes)
        }
    }

    @Test func underlinedSpaceSplitsSegment() async throws {
        let joined = try await scene("! \"", family: "Apple Chancery")
        defer { joined.fixture.model.shutdown() }
        let font = joined.font.font(bold: false, italic: false)
        let apart = shaped("!", font) + shaped("\"", font)
        try #require(joined.font.family == "Apple Chancery")
        try #require(joined.layout().runs.flatMap(\.glyphs) != apart)
        let split = try await scene("!\u{1b}[4m \u{1b}[24m\"", family: "Apple Chancery")
        defer { split.fixture.model.shutdown() }
        #expect(split.cell(1).flags & ROKAN_CELL_UNDERLINE != 0)
        #expect(split.layout().runs.flatMap(\.glyphs) == apart)
    }

    @Test func strictWidthFit() async throws {
        let scene = try await scene("\u{1200}")
        defer { scene.fixture.model.shutdown() }
        let base = scene.font.font(bold: false, italic: false)
        let line = CTLineCreateWithAttributedString(CFAttributedStringCreate(nil, "\u{1200}" as CFString, [kCTFontAttributeName: base] as CFDictionary))
        let natural = CGFloat(CTLineGetTypographicBounds(line, nil, nil, nil))
        try #require(natural > scene.font.cellWidth && natural <= scene.font.cellWidth * 1.02)
        let runs = scene.layout().runs
        let width = runs.reduce(CGFloat(0)) { total, run in
            total + CTFontGetAdvancesForGlyphs(run.font, .horizontal, run.glyphs, nil, run.glyphs.count)
        }
        #expect(!runs.isEmpty && width <= scene.font.cellWidth + 0.001)
    }

    @Test func doubleUnderlineGap() async throws {
        let scene = try await scene("\u{1b}[4:2m  ", scale: 1)
        defer { scene.fixture.model.shutdown() }
        #expect(scene.cell(0).flags & ROKAN_CELL_DOUBLE_UNDERLINE != 0)
        let bitmap = scene.bitmap()
        let background = rgb(scene.cell(0).bg)
        let x = scene.pixels(0).lowerBound + scene.pixels(0).count / 2
        let inked = (0..<bitmap.height).filter { y in zip(bitmap.rgb(x, y), background).map { abs($0 - $1) }.max()! > 60 }
        let runs = inked.indices.filter { $0 == 0 || inked[$0] != inked[$0 - 1] + 1 }.count
        #expect(runs == 2)
    }

    @Test func combiningMarkRenders() async throws {
        let marked = try await scene("e\u{301}")
        defer { marked.fixture.model.shutdown() }
        let plain = try await scene("e")
        defer { plain.fixture.model.shutdown() }
        #expect(marked.bitmap().bytes != plain.bitmap().bytes)
    }

    @Test func ligatureBaseline() async throws {
        let ligature = try await scene("->")
        defer { ligature.fixture.model.shutdown() }
        let font = ligature.font.font(bold: false, italic: false)
        let independent = shaped("-", font) + shaped(">", font)
        #expect(!ligature.layout().runs.isEmpty && ligature.layout().runs.flatMap(\.glyphs) != independent)
        let broken = try await scene("-\u{1b}[4m>")
        defer { broken.fixture.model.shutdown() }
        #expect(broken.layout().runs.flatMap(\.glyphs) == independent)
    }
}
