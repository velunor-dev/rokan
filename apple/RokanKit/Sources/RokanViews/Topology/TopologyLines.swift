// All lines of the topology with their arrows and dots in one canvas above the cards, so an arrow or a dot lies on the edge
// of its card. What stands in a label is left out of it, so a line ends at the label, also where that is dimmed.
//
// A line whose width covers an odd number of pixels is drawn half a pixel lower: its level parts then cover whole pixels.
//
// The plan leaves a fixed room for an arrow and for a dot, so they keep their size at every scale of the application. A dot
// says where a line starts, so it is gray also on a line in trouble.
//
// The lines move with the cards: `step` runs to `turn` while they go from the places before to the new ones.
// shortcut: a line that is still moving when the next plan comes starts from its last planned place, not from where it is;
// keep the drawn strokes once plans follow each other within 200 ms.
import RokanCore
import RokanKit
import SwiftUI

struct TopologyInk {
    let theme: Theme
    let scale: CGFloat

    init(_ theme: Theme) {
        self.theme = theme
        scale = CGFloat(theme.metrics.scale)
    }

    private func grey(_ part: CGFloat) -> Color {
        let (from, to) = (theme.nsColor(.textDisabled), theme.nsColor(.textTertiary))
        return Color(nsColor: from.blended(withFraction: part, of: to) ?? from)
    }

    var line: Color { grey(0.15) }
    var end: Color { grey(0.63) }

    func stroke(direct: Bool, strong: Bool) -> StrokeStyle {
        StrokeStyle(lineWidth: (direct || strong ? 2 : 1.5) * scale, lineCap: .round, dash: direct ? [scale, 5 * scale] : [])
    }

    func arrow(_ tip: CGPoint, right: Bool) -> Path {
        let way: CGFloat = right ? 1 : -1
        return head(CGPoint(x: tip.x - way, y: tip.y), length: 8 * way, half: 4.5)
    }

    func head(_ tip: CGPoint, length: CGFloat, half: CGFloat) -> Path {
        Path { path in
            path.move(to: tip)
            path.addLine(to: CGPoint(x: tip.x - length, y: tip.y - half))
            path.addQuadCurve(to: CGPoint(x: tip.x - length, y: tip.y + half), control: CGPoint(x: tip.x - 0.75 * length, y: tip.y))
            path.closeSubpath()
        }
    }

    func dot(_ center: CGPoint) -> Path {
        Path(ellipseIn: CGRect(x: center.x - 4, y: center.y - 4, width: 8, height: 8))
    }
}

struct TopologyLines: View, Animatable {
    struct Look: Equatable {
        let tone: ThemeColorName?
        let direct: Bool
        let selected: Bool
        let hovered: Bool
        let dimmed: Bool
    }

    let scene: TopologyScene
    let before: [TopologyKey: TopologyStroke]
    let looks: [Look]
    let theme: Theme
    let turn: Int
    var step: Double
    @Environment(\.displayScale) private var displayScale

    nonisolated var animatableData: Double {
        get { step }
        set { step = newValue }
    }

    var body: some View {
        let part = min(max(1 - (Double(turn) - step), 0), 1)
        let strokes = zip(scene.links, scene.strokes).map { $1.moved(from: before[$0], by: part) }
        let order = looks.indices.sorted { rank(looks[$0]) < rank(looks[$1]) }
        let ink = TopologyInk(theme)
        let margin = scene.metrics.margin
        Canvas { context, size in
            context.translateBy(x: margin, y: margin)
            var lines = context
            var room = Path(CGRect(x: -margin, y: -margin, width: size.width, height: size.height))
            for stroke in strokes { room.addRect(stroke.box) }
            lines.clip(to: room, style: FillStyle(eoFill: true))
            for index in order {
                let look = looks[index], style = ink.stroke(direct: look.direct, strong: look.selected)
                var layer = lines
                layer.opacity = look.dimmed ? TopologyMetrics.dimmed : 1
                layer.translateBy(x: 0, y: shift(style.lineWidth))
                layer.stroke(strokes[index].path, with: .color(color(look, look.tone, ink.line)), style: style)
            }
            for index in order {
                let look = looks[index], stroke = strokes[index], (arrow, dot) = (color(look, look.tone, ink.end), color(look, nil, ink.end))
                var layer = context
                layer.opacity = look.dimmed ? TopologyMetrics.dimmed : 1
                layer.translateBy(x: 0, y: shift(ink.stroke(direct: look.direct, strong: look.selected).lineWidth))
                for (tip, right) in zip(stroke.arrows, stroke.right) { layer.fill(ink.arrow(tip, right: right), with: .color(arrow)) }
                for place in stroke.dots {
                    layer.fill(ink.dot(place), with: .color(theme.color(.background)))
                    layer.stroke(ink.dot(place), with: .color(dot), lineWidth: 1.5)
                }
            }
        }
        .frame(width: scene.size.width + 2 * margin, height: scene.size.height + 2 * margin)
        .padding(-margin)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    private func rank(_ look: Look) -> Int { look.selected ? 2 : look.hovered ? 1 : 0 }

    private func color(_ look: Look, _ tone: ThemeColorName?, _ plain: Color) -> Color {
        if let tone { return theme.color(tone) }
        return look.selected ? theme.color(.textEmphasis) : look.hovered ? theme.color(.textSecondary) : plain
    }

    private func shift(_ width: CGFloat) -> CGFloat {
        (width * displayScale).rounded().truncatingRemainder(dividingBy: 2) == 1 ? 0.5 / displayScale : 0
    }
}

struct TopologySample: View {
    let text: String
    let direct: Bool
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let ink = TopologyInk(theme)
        let size = CGSize(width: 28 * ink.scale, height: 8 * ink.scale), middle = size.height / 2
        HStack(spacing: CGFloat(theme.metrics.radius)) {
            ZStack {
                Path { path in
                    path.move(to: CGPoint(x: 0, y: middle))
                    path.addLine(to: CGPoint(x: 20 * ink.scale, y: middle))
                }
                .stroke(ink.end, style: ink.stroke(direct: direct, strong: false))
                ink.head(CGPoint(x: size.width, y: middle), length: size.height, half: middle).fill(ink.end)
            }
            .frame(width: size.width, height: size.height)
            .accessibilityHidden(true)
            Text(verbatim: text)
        }
    }
}
