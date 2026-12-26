// Shared mock terminal rows and bitmap comparisons for RendererTests and CorpusTests.
// Resize before feeding the fixture so wrapping matches its grid.
import CoreText
import Foundation
import RokanCore
import RokanKit
import rokan_appFFI
@testable import RokanTerminal
import Testing

@MainActor struct Bitmap {
    let width: Int
    let height: Int
    let bytes: [UInt8]

    init(_ image: CGImage) {
        width = image.width
        height = image.height
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let info = CGImageAlphaInfo.premultipliedLast.rawValue | CGBitmapInfo.byteOrder32Big.rawValue
        bytes.withUnsafeMutableBytes { buffer in
            let context = CGContext(
                data: buffer.baseAddress, width: image.width, height: image.height, bitsPerComponent: 8,
                bytesPerRow: image.width * 4, space: RowScene.srgb, bitmapInfo: info
            )!
            context.draw(image, in: CGRect(x: 0, y: 0, width: image.width, height: image.height))
        }
        self.bytes = bytes
    }

    func rgb(_ x: Int, _ y: Int) -> [Int] {
        let offset = (y * width + x) * 4
        return (0..<3).map { Int(bytes[offset + $0]) }
    }
}

@MainActor struct RowScene {
    static let srgb = CGColorSpace(name: CGColorSpace.sRGB)!

    let fixture: Fixture
    let session: String
    let handle: TerminalHandle
    let font: TerminalFont
    let layouter: RowLayouter
    let theme: Theme
    let space: CGColorSpace

    static func make(
        _ bytes: Data, fixture: Fixture, cols: UInt16? = nil, rows: UInt16? = nil, family: String = "JetBrains Mono", space: CGColorSpace = srgb,
        scale: CGFloat = 2
    ) async throws -> RowScene {
        TerminalFonts.register()
        let sessions = fixture.app.sessions()
        let session = sessions.openLocal()
        let handle = try #require(TerminalHandle(sessions: sessions, session: session))
        let font = TerminalFont(family: family, size: 13, scale: scale)
        if let cols, let rows {
            let pixels = { (points: CGFloat) in UInt16((points * scale).rounded()) }
            rokan_term_resize(handle.raw, cols, rows, pixels(font.cellWidth), pixels(font.cellHeight))
        }
        #expect(fixture.app.mockFeed(session: session, bytes: bytes))
        let theme = fixture.model.settings.theme
        let layouter = RowLayouter(font: font, colors: ColorCache(colorSpace: space), theme: theme)
        return RowScene(fixture: fixture, session: session, handle: handle, font: font, layouter: layouter, theme: theme, space: space)
    }

    var width: Int { handle.withFrame { Int((CGFloat($0.pointee.cols) * font.cellWidth * font.scale).rounded()) }! }
    var height: Int { Int((font.cellHeight * font.scale).rounded()) }

    func layout(row: Int = 0) -> RowLayout {
        handle.withFrame { layouter.layout(frame: $0, row: row) }!
    }

    func bitmap(row: Int = 0) -> Bitmap {
        bitmap(layout(row: row))
    }

    func bitmap(_ layout: RowLayout) -> Bitmap {
        Bitmap(RowRenderer.render([layout], width: width, height: height, colorSpace: space)![0])
    }

    func cell(_ col: Int, row: Int = 0) -> RokanCell {
        handle.withFrame { $0.pointee.cells[row * Int($0.pointee.cols) + col] }!
    }

    func pixels(_ col: Int) -> ClosedRange<Int> {
        let start = Int((CGFloat(col) * font.cellWidth * font.scale).rounded())
        return start...(Int((CGFloat(col + 1) * font.cellWidth * font.scale).rounded()) - 1)
    }
}

func rgb(_ value: UInt32) -> [Int] {
    [Int(value >> 16 & 0xFF), Int(value >> 8 & 0xFF), Int(value & 0xFF)]
}

func close(_ a: [Int], _ b: [Int], _ tolerance: Int) -> Bool {
    zip(a, b).allSatisfy { abs($0 - $1) <= tolerance }
}

@MainActor func inked(_ bitmap: Bitmap, _ background: [Int], columns: ClosedRange<Int>) -> [Int] {
    columns.filter { x in
        (0..<bitmap.height).contains { y in zip(bitmap.rgb(x, y), background).map { abs($0 - $1) }.max()! > 60 }
    }
}
