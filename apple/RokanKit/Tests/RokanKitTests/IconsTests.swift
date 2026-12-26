import AppKit
import RokanCore
@testable import RokanViews
import Testing

@MainActor struct IconsTests {
    @Test(arguments: [Icon.trash, .starFill, .sidebarMirror, .spinner, .puzzle])
    func templateIconsAreSixteenPoints(_ icon: Icon) {
        let image = NSImage.icon(icon)
        #expect(image.size == NSSize(width: 16, height: 16))
        #expect(image.isTemplate)
        #expect(image === NSImage.icon(icon))
    }

    private func bitmap(_ image: NSImage, scale: Int = 1) -> NSBitmapImageRep {
        let side = Int(image.size.width) * scale
        let bitmap = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: side, pixelsHigh: side,
                                      bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                      colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)!
        NSGraphicsContext.saveGraphicsState()
        let context = NSGraphicsContext(bitmapImageRep: bitmap)!
        NSGraphicsContext.current = context
        context.cgContext.scaleBy(x: CGFloat(scale), y: CGFloat(scale))
        image.draw(in: NSRect(origin: .zero, size: image.size))
        NSGraphicsContext.restoreGraphicsState()
        return bitmap
    }

    @Test func everySVGDecodesAndDrawsOpaquePixels() throws {
        let directory = URL(filePath: #filePath).deletingLastPathComponent().appending(path: "../../../../crates/app/icons")
        let files = try FileManager.default.contentsOfDirectory(at: directory, includingPropertiesForKeys: nil)
            .filter { $0.pathExtension == "svg" }
        try #require(!files.isEmpty)
        for file in files {
            let data = try Data(contentsOf: file)
            let image = try #require(NSImage(data: data), "\(file.lastPathComponent)")
            try #require(image.size == NSSize(width: 16, height: 16), "\(file.lastPathComponent)")
            let pixels = bitmap(image, scale: 4)
            let side = pixels.pixelsWide
            let opaque = (0..<(side * side)).contains { pixels.colorAt(x: $0 % side, y: $0 / side)?.alphaComponent == 1 }
            #expect(opaque, "\(file.lastPathComponent)")
        }
    }

    @Test(arguments: [ManageSection.services, .cron, .logs, .firewall, .security, .sites, .certs].map(\.symbol)
        + [.gear, .bell, .arrowClockwise])
    func iconPartsDrawDistinctMasks(_ icon: Icon) throws {
        let original = bitmap(NSImage.icon(icon), scale: 4)
        let masks = try iconMotion(icon: icon).map { part in
            bitmap(try #require(NSImage(data: part.svg)), scale: 4)
        }
        var visible = Set<Int>()
        for y in 0..<original.pixelsHigh {
            for x in 0..<original.pixelsWide {
                var alpha: CGFloat = 0
                for (index, mask) in masks.enumerated() {
                    let coverage = mask.colorAt(x: x, y: y)!.alphaComponent
                    if coverage == 1 { visible.insert(index) }
                    alpha += coverage
                }
                let expected = original.colorAt(x: x, y: y)!.alphaComponent
                if abs(alpha - expected) >= 0.5 {
                    Issue.record("Mask coverage at (\(x), \(y)) was \(alpha), expected \(expected)")
                    return
                }
            }
        }
        #expect(visible.count == masks.count)
    }

    @Test func tintedIconUsesTheColor() throws {
        let image = NSImage.icon(.circleFill, size: 14, color: .systemRed)
        #expect(!image.isTemplate)
        #expect(image.size == NSSize(width: 14, height: 14))
        let bitmap = bitmap(image)
        let center = try #require(bitmap.colorAt(x: 7, y: 7)?.usingColorSpace(.sRGB))
        let red = try #require(NSColor.systemRed.usingColorSpace(.sRGB))
        #expect(center.alphaComponent == 1)
        #expect(abs(center.redComponent - red.redComponent) < 0.02)
        #expect(abs(center.greenComponent - red.greenComponent) < 0.02)
        #expect(abs(center.blueComponent - red.blueComponent) < 0.02)
        for (x, y) in [(0, 0), (13, 0), (0, 13), (13, 13)] {
            #expect(bitmap.colorAt(x: x, y: y)?.alphaComponent == 0)
        }
    }
}
