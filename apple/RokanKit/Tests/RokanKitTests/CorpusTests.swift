// Checks Mac terminal frames and glyphs against crates/term/tests/ref/fixtures.json from the Rust corpus.
// The mock alt theme matches the corpus default palette. Apply selection after input as in the Rust tests
// and compare zero-width marks byte for byte. RendererTests covers ligature shaping.
import CoreText
import Foundation
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
import Testing

@MainActor struct CorpusTests {
    struct Case: Decodable {
        let name: String
        let cols: UInt16
        let rows: UInt16
        let input: String
        let selection: [[UInt16]]?
        let cells: [Cell]
        let cursor: [Int]

        var bytes: Data {
            let digits = Array(input.utf8)
            return Data(stride(from: 0, to: digits.count, by: 2).map { UInt8(String(decoding: digits[$0..<$0 + 2], as: UTF8.self), radix: 16)! })
        }
    }

    struct Cell: Decodable {
        let col: Int
        let row: Int
        let ch: UInt32
        let zerowidth: String
        let fg: UInt32
        let bg: UInt32
        let flags: UInt32

        var blank: Bool { (ch == 0 || ch == 0x20) && zerowidth.isEmpty }
    }

    private func cases() throws -> [Case] {
        let ancestors = sequence(first: URL(filePath: #filePath).deletingLastPathComponent()) {
            $0.pathComponents.count > 1 ? $0.deletingLastPathComponent() : nil
        }
        let root = try #require(ancestors.first { FileManager.default.fileExists(atPath: $0.appending(path: "Cargo.toml").path) })
        let url = root.appending(path: "crates/term/tests/ref/fixtures.json")
        return try JSONDecoder().decode([Case].self, from: Data(contentsOf: url))
    }

    private func scene(_ fixture: Case, input: Data? = nil) async throws -> RowScene {
        let app = try await Fixture.make(.userThemes, settings: #"{"format":1,"theme":"alt"}"#)
        let scene = try await RowScene.make(input ?? fixture.bytes, fixture: app, cols: fixture.cols, rows: fixture.rows)
        if let selection = fixture.selection {
            rokan_term_select_start(scene.handle.raw, UInt8(ROKAN_SELECT_SIMPLE), selection[0][0], selection[0][1], UInt8(ROKAN_SIDE_LEFT))
            rokan_term_select_update(scene.handle.raw, selection[1][0], selection[1][1], UInt8(ROKAN_SIDE_RIGHT))
        }
        return scene
    }

    private func owned(_ scene: RowScene, _ cell: Cell) -> [GlyphRun] {
        let layout = scene.layout(row: cell.row)
        return layout.runs(owning: cell.col..<(cell.col + 1), shift: 0, color: ColorCache(colorSpace: scene.space).color(cell.fg))
    }

    @Test func fixturesMatchFrameAndLayout() async throws {
        let spacers = ROKAN_CELL_WIDE_SPACER | ROKAN_CELL_LEADING_WIDE_SPACER
        let fixtures = try cases()
        #expect(!fixtures.isEmpty)
        for fixture in fixtures {
            let scene = try await scene(fixture)
            defer { scene.fixture.model.shutdown() }
            let checked: Void? = scene.handle.withFrame { frame in
                let f = frame.pointee
                guard (f.cols, f.rows) == (fixture.cols, fixture.rows) else {
                    Issue.record("\(fixture.name) is \(f.cols)x\(f.rows)")
                    return
                }
                for expect in fixture.cells {
                    let cell = f.cells[expect.row * Int(f.cols) + expect.col]
                    let zerowidth: [UInt8] = cell.extra == 0 ? [] : {
                        let extra = f.extras[Int(cell.extra) - 1]
                        return Array(UnsafeBufferPointer(start: f.strings + Int(extra.zerowidth_offset), count: Int(extra.zerowidth_len)))
                    }()
                    #expect(
                        (cell.ch, zerowidth, cell.fg, cell.bg, cell.flags)
                            == (expect.ch, Array(expect.zerowidth.utf8), expect.fg, expect.bg, expect.flags),
                        "\(fixture.name) at (\(expect.col), \(expect.row))"
                    )
                }
                #expect([Int(f.cursor.col), Int(f.cursor.row), Int(f.cursor.shape)] == fixture.cursor, "\(fixture.name) cursor")
            }
            #expect(checked != nil, "\(fixture.name) has no frame")
            let background = rgb(scene.handle.withFrame { $0.pointee.background }!)
            let theme = scene.theme.nsColor(.selectionRow).usingColorSpace(.sRGB)!
            let selection = [theme.redComponent, theme.greenComponent, theme.blueComponent].map { Int(($0 * 255).rounded()) }
            for cell in fixture.cells {
                let label: Comment = "\(fixture.name) at (\(cell.col), \(cell.row))"
                let glyphs = owned(scene, cell)
                if cell.flags & spacers != 0 {
                    #expect(glyphs.isEmpty, label)
                } else if cell.flags & ROKAN_CELL_WIDE != 0 {
                    let row = scene.layout(row: cell.row)
                    let alone = RowLayout(text: row.text, scale: row.scale, background: row.background, fills: [], runs: glyphs, decorations: [])
                    let ink = inked(scene.bitmap(alone), background, columns: 0...(scene.width - 1))
                    let cells = scene.pixels(cell.col).lowerBound...scene.pixels(cell.col + 1).upperBound
                    #expect(!glyphs.isEmpty && !ink.isEmpty && ink.allSatisfy { cells.contains($0) }, label)
                } else if cell.blank || cell.flags & ROKAN_CELL_HIDDEN != 0 {
                    #expect(glyphs.isEmpty, label)
                } else {
                    #expect(!glyphs.isEmpty, label)
                }
                if cell.flags & ROKAN_CELL_SELECTED != 0 {
                    let bitmap = scene.bitmap(row: cell.row)
                    let shown = scene.pixels(cell.col).contains { x in (0..<bitmap.height).contains { close(bitmap.rgb(x, $0), selection, 2) } }
                    #expect(shown, label)
                }
            }
        }
    }

    @Test func combiningFixtureChangesInk() async throws {
        let fixture = try #require(try cases().first { $0.name == "combining" })
        let marked = fixture.cells.filter { !$0.zerowidth.isEmpty }
        try #require(!marked.isEmpty)
        let marks = Set(marked.flatMap(\.zerowidth.unicodeScalars))
        let text = String(decoding: fixture.bytes, as: UTF8.self)
        let stripped = String(String.UnicodeScalarView(text.unicodeScalars.filter { !marks.contains($0) }))
        let scene = try await scene(fixture)
        defer { scene.fixture.model.shutdown() }
        let plain = try await self.scene(fixture, input: Data(stripped.utf8))
        defer { plain.fixture.model.shutdown() }
        for cell in marked {
            let span = cell.flags & ROKAN_CELL_WIDE != 0 ? 2 : 1
            let columns = scene.pixels(cell.col).lowerBound...scene.pixels(cell.col + span - 1).upperBound
            let pixels = { (bitmap: Bitmap) in columns.flatMap { x in (0..<bitmap.height).map { bitmap.rgb(x, $0) } } }
            #expect(pixels(scene.bitmap(row: cell.row)) != pixels(plain.bitmap(row: cell.row)), "combining at (\(cell.col), \(cell.row))")
        }
    }

    @Test func zwjFixtureDrawsSeparateEmoji() async throws {
        let fixture = try #require(try cases().first { $0.name == "zwj_emoji" })
        let wide = fixture.cells.filter { $0.flags & ROKAN_CELL_WIDE != 0 }
        try #require(!wide.isEmpty)
        let scene = try await scene(fixture)
        defer { scene.fixture.model.shutdown() }
        for cell in wide {
            #expect(!owned(scene, cell).isEmpty, "zwj_emoji at (\(cell.col), \(cell.row))")
        }
    }
}
