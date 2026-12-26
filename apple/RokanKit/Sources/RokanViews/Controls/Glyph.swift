// Draw the two-column grip directly because the system grid symbols do not include this layout.
import RokanKit
import SwiftUI

extension Image {
    func glyph(_ size: CGFloat) -> some View {
        resizable().scaledToFit().frame(width: size, height: size)
    }
}

struct DragGrip: View {
    @Environment(SettingsStore.self) private var settings

    static func dots(diameter: CGFloat) -> Path {
        Path { path in
            for x in 0..<2 {
                for y in 0..<3 {
                    path.addEllipse(in: CGRect(x: CGFloat(2 * x) * diameter, y: CGFloat(2 * y) * diameter,
                                               width: diameter, height: diameter))
                }
            }
        }
    }

    var body: some View {
        let dot = CGFloat(settings.theme.metrics.accentLine)
        Self.dots(diameter: dot)
            .fill(settings.theme.color(.icon))
            .frame(width: 3 * dot, height: 5 * dot)
            .accessibilityElement()
    }
}
