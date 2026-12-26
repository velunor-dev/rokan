// Convert sRGB frame colors (0x00RRGGBB) and theme colors into the row bitmap space to avoid per-row color
// matching on commit. Rebuild the cache when the space changes. Bound it because truecolor output is unbounded.
// Eviction may break identity matches and cause a redundant draw, never a different color.
import AppKit
import RokanKit

@MainActor public final class ColorCache {
    static let limit = 4096
    private let space: CGColorSpace
    private let srgb = CGColorSpace(name: CGColorSpace.sRGB)!
    private(set) var colors: [UInt32: CGColor] = [:]

    public init(colorSpace: CGColorSpace) {
        space = colorSpace
    }

    public func color(_ rgb: UInt32) -> CGColor {
        if let hit = colors[rgb] { return hit }
        if colors.count >= Self.limit { colors.removeAll(keepingCapacity: true) }
        let channel = { (shift: UInt32) in CGFloat(rgb >> shift & 0xFF) / 255 }
        let made = CGColor(colorSpace: srgb, components: [channel(16), channel(8), channel(0), 1])!
            .converted(to: space, intent: .defaultIntent, options: nil)!
        colors[rgb] = made
        return made
    }

    public func color(_ name: ThemeColorName, theme: Theme, alpha: CGFloat = 1) -> CGColor {
        let srgb = theme.nsColor(name)
        let channel = { (value: CGFloat) in UInt32((value * 255).rounded()) }
        let color = color(channel(srgb.redComponent) << 16 | channel(srgb.greenComponent) << 8 | channel(srgb.blueComponent))
        return alpha == 1 ? color : color.copy(alpha: alpha)!
    }
}
