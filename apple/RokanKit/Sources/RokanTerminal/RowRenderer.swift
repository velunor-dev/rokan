// Rasterize immutable row layouts in parallel. Each concurrentPerform iteration owns a context and exactly
// one slot in a fixed buffer. Empty rows with the same background share one immutable bitmap per batch.
// Read the slots only after all workers finish and reject incomplete frames.
//
// Dimensions are device pixels. Match ColorCache to the bitmap space. Some extended-range screen spaces need
// floating-point components, so probe for 8-bit support and fall back to sRGB when necessary.
import CoreGraphics
import CoreText
import Foundation

private extension RowLayout {
    var isBlank: Bool { runs.isEmpty && fills.isEmpty && decorations.isEmpty }
}

public enum RowRenderer {
    private final class Slots: @unchecked Sendable {
        let images: UnsafeMutableBufferPointer<CGImage?>

        init(count: Int) {
            images = .allocate(capacity: count)
            images.initialize(repeating: nil)
        }

        deinit {
            images.deinitialize()
            images.deallocate()
        }
    }

    private static let srgb = CGColorSpace(name: CGColorSpace.sRGB)!

    public static func space(for screen: CGColorSpace?) -> CGColorSpace {
        guard let screen, context(width: 1, height: 1, colorSpace: screen) != nil else { return srgb }
        return screen
    }

    public static func render(_ layouts: [RowLayout], width: Int, height: Int, colorSpace: CGColorSpace) -> [CGImage]? {
        let slots = Slots(count: layouts.count)
        let blank = layouts.first(where: \.isBlank)
        let background = blank.flatMap { draw($0, width: width, height: height, colorSpace: colorSpace) }
        DispatchQueue.concurrentPerform(iterations: layouts.count) { index in
            let row = layouts[index]
            slots.images[index] = row.isBlank && row.background === blank?.background
                ? background : draw(row, width: width, height: height, colorSpace: colorSpace)
        }
        let images = slots.images.compactMap { $0 }
        return images.count == layouts.count ? images : nil
    }

    private static func context(width: Int, height: Int, colorSpace: CGColorSpace) -> CGContext? {
        let info = CGImageAlphaInfo.premultipliedFirst.rawValue | CGBitmapInfo.byteOrder32Little.rawValue
        return CGContext(data: nil, width: width, height: height, bitsPerComponent: 8, bytesPerRow: 0, space: colorSpace, bitmapInfo: info)
    }

    private static func draw(_ layout: RowLayout, width: Int, height: Int, colorSpace: CGColorSpace) -> CGImage? {
        guard let context = context(width: width, height: height, colorSpace: colorSpace) else { return nil }
        context.setFillColor(layout.background)
        context.fill(CGRect(x: 0, y: 0, width: width, height: height))
        context.scaleBy(x: layout.scale, y: layout.scale)
        for fill in layout.fills {
            context.setFillColor(fill.color)
            context.fill(fill.rect)
        }
        context.textMatrix = .identity
        for run in layout.runs {
            context.setFillColor(run.color)
            CTFontDrawGlyphs(run.font, run.glyphs, run.positions, run.glyphs.count, context)
        }
        for fill in layout.decorations {
            context.setFillColor(fill.color)
            context.fill(fill.rect)
        }
        return context.makeImage()
    }
}
