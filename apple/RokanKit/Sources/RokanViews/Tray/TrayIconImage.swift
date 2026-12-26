// Menu bar template artwork uses flipped coordinates and inherits the status button's tint.
import AppKit
import RokanCore

public enum TrayIconImage {
    private static let normal = draw(.normal)
    private static let attention = draw(.attention)
    private static let locked = draw(.locked)

    public static func image(for icon: TrayIcon) -> NSImage {
        switch icon {
        case .normal: normal
        case .attention: attention
        case .locked: locked
        }
    }

    private static func draw(_ icon: TrayIcon) -> NSImage {
        let image = NSImage(size: NSSize(width: 16, height: 16), flipped: true) { _ in
            NSColor.black.set()
            let outline = NSBezierPath(roundedRect: NSRect(x: 1.5, y: 2.5, width: 13, height: 11), xRadius: 2.5, yRadius: 2.5)
            outline.lineWidth = 1.5
            outline.stroke()
            let glyph = NSBezierPath()
            glyph.lineWidth = 1.5
            glyph.lineCapStyle = .round
            glyph.lineJoinStyle = .round
            if icon == .locked {
                glyph.move(to: NSPoint(x: 6.25, y: 7.5))
                glyph.line(to: NSPoint(x: 6.25, y: 6.5))
                glyph.curve(to: NSPoint(x: 9.75, y: 6.5), controlPoint1: NSPoint(x: 6.25, y: 4), controlPoint2: NSPoint(x: 9.75, y: 4))
                glyph.line(to: NSPoint(x: 9.75, y: 7.5))
                NSBezierPath(roundedRect: NSRect(x: 4.75, y: 7.5, width: 6.5, height: 4), xRadius: 1, yRadius: 1).fill()
            } else {
                glyph.move(to: NSPoint(x: 4.5, y: 6.5))
                glyph.line(to: NSPoint(x: 6.5, y: 8))
                glyph.line(to: NSPoint(x: 4.5, y: 9.5))
                glyph.move(to: NSPoint(x: 8.5, y: 10))
                glyph.line(to: NSPoint(x: 11.5, y: 10))
                if icon == .attention {
                    NSBezierPath(ovalIn: NSRect(x: 11, y: 0, width: 5, height: 5)).fill()
                }
            }
            glyph.stroke()
            return true
        }
        image.isTemplate = true
        return image
    }
}
