import RokanCore
import RokanKit
import SwiftUI

@MainActor extension NSImage {
    private static var templates: [Icon: NSImage] = [:]

    static func icon(_ icon: Icon) -> NSImage {
        if let image = templates[icon] { return image }
        let image = NSImage(data: iconSvg(icon: icon))!
        image.isTemplate = true
        templates[icon] = image
        return image
    }

    private struct Variant: Hashable {
        let icon: Icon
        let size: CGFloat
        let color: NSColor?
    }

    private static var variants: [Variant: NSImage] = [:]

    static func icon(_ icon: Icon, size: CGFloat) -> NSImage {
        let key = Variant(icon: icon, size: size, color: nil)
        if let image = variants[key] { return image }
        let template = self.icon(icon)
        if template.size.width == size { return template }
        let image = template.copy() as! NSImage
        image.size = NSSize(width: size, height: size)
        variants[key] = image
        return image
    }

    static func icon(_ icon: Icon, size: CGFloat, color: NSColor) -> NSImage {
        let key = Variant(icon: icon, size: size, color: color)
        if let image = variants[key] { return image }
        let template = self.icon(icon)
        let image = NSImage(size: NSSize(width: size, height: size), flipped: false) { rect in
            template.draw(in: rect)
            color.setFill()
            rect.fill(using: .sourceAtop)
            return true
        }
        variants[key] = image
        return image
    }
}

extension Image {
    @MainActor init(icon: Icon) {
        self = Image(nsImage: .icon(icon)).renderingMode(.template)
    }
}

struct LabelIcon: View {
    let icon: Icon
    @Environment(SettingsStore.self) private var settings
    @Environment(\.imageScale) private var scale

    var body: some View {
        let metrics = settings.theme.metrics
        Image(icon: icon).glyph(CGFloat(scale == .small ? metrics.iconSmall : metrics.icon))
    }
}

extension Label where Title == Text, Icon == LabelIcon {
    @MainActor init(_ title: String, icon: RokanCore.Icon) {
        self.init { Text(title) } icon: { LabelIcon(icon: icon) }
    }
}

extension Theme {
    @MainActor func emptyStateLabel(_ title: String, icon: Icon) -> some View {
        Label { Text(title) } icon: { Image(icon: icon).glyph(CGFloat(metrics.h36)) }
    }
}
