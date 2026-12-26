// Where everything of the topology stands and what lies under the pointer. The core places hosts, labels and lines; here
// their texts are measured with the fonts they are drawn in. Every coordinate is relative to the top left corner of the
// graph.
//
// A label is measured in the weight it has when it is selected, so nothing moves with the selection, and its width is even,
// which puts its middle and both of its edges on whole points. One that is a little wider than its column takes the space
// from the bends beside it, so the columns keep their distance. Its digits all have one width, so a new delay of the same
// length changes nothing.
// Where lines overlap, the pointer is on the one that is drawn on top: first those that item(at:above:) is given, then
// the last of the others.
//
// TopologyLayout asks for a plan only when the hosts, the lines or a size differ from the last time. It keeps the strokes
// of the plan before, from which the lines move to their new places.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct TopologyMetrics: Equatable {
    static let dimmed = 0.35

    let scale: CGFloat

    init(_ theme: Theme) { scale = CGFloat(theme.metrics.scale) }

    private func whole(_ size: CGFloat) -> CGFloat { (size * scale).rounded() }
    private func even(_ size: CGFloat) -> CGFloat { 2 * (size * scale / 2).rounded() }

    var host: CGSize { CGSize(width: even(160), height: even(52)) }
    var column: CGFloat { even(112) }
    var tile: CGFloat { even(28) }
    var chip: CGFloat { even(22) }
    var chipIcon: CGFloat { even(12) }
    var note: CGFloat { whole(14) }
    var noteGap: CGFloat { whole(3) }
    var dot: CGFloat { even(20) }
    var halo: CGFloat { whole(3) }
    var spinner: CGFloat { even(10) }
    var margin: CGFloat { whole(12) }
    var reach: CGFloat { 5 * scale }
    var grid: CGFloat { whole(24) }

    fileprivate func sizes(widest: CGFloat, boxes: [CGFloat]) -> TopologySizes {
        let width = max(column, widest)
        return TopologySizes(
            hostWidth: Float(host.width), hostHeight: Float(host.height), labelWidth: Float(width),
            labelAbove: Float(chip / 2), labelBelow: Float(chip / 2 + noteGap + note),
            gap: Float(max(whole(36), whole(42) - (width - column) / 2)), labelWidths: boxes.map(Float.init)
        )
    }
}

extension Theme {
    func topologyNote(_ weight: NSFont.Weight = .regular) -> NSFont {
        let font = Theme.uiFont(family: uiFamily, size: CGFloat(metrics.count), weight: weight)
        let digits: [NSFontDescriptor.FeatureKey: Int] = [.typeIdentifier: kNumberSpacingType, .selectorIdentifier: kMonospacedNumbersSelector]
        return NSFont(descriptor: font.fontDescriptor.addingAttributes([.featureSettings: [digits]]), size: font.pointSize) ?? font
    }
}

struct TopologyStroke: Equatable {
    var points: [CGPoint]
    var arrows: [CGPoint]
    let right: [Bool]
    var dots: [CGPoint]
    var box: CGRect

    var path: Path {
        Path { path in
            path.move(to: points[0])
            for at in stride(from: 1, to: points.count, by: 3) {
                path.addCurve(to: points[at + 2], control1: points[at], control2: points[at + 1])
            }
        }
    }

    func moved(from old: TopologyStroke?, by part: CGFloat) -> TopologyStroke {
        guard part < 1, let old, old.points.count == points.count, old.right == right, old.dots.count == dots.count else { return self }
        let between = { (a: CGPoint, b: CGPoint) in CGPoint(x: a.x + (b.x - a.x) * part, y: a.y + (b.y - a.y) * part) }
        var stroke = self
        stroke.points = zip(old.points, points).map(between)
        stroke.arrows = zip(old.arrows, arrows).map(between)
        stroke.dots = zip(old.dots, dots).map(between)
        stroke.box.origin = between(old.box.origin, box.origin)
        return stroke
    }
}

struct TopologyScene: Equatable {
    let hosts: [String]
    let links: [TopologyKey]
    let sizes: TopologySizes
    let plan: TopologyPlan
    let metrics: TopologyMetrics
    let strokes: [TopologyStroke]
    private let notes: [CGFloat]
    private let reach: [Path]

    fileprivate init(_ input: TopologyLayout.Input) {
        (hosts, links, metrics, notes) = (input.hosts, input.links, input.metrics, input.notes)
        let sizes = metrics.sizes(widest: (input.boxes + notes).max() ?? 0, boxes: input.boxes)
        let plan = topologyPlan(hosts: UInt32(hosts.count), links: input.ends, sizes: sizes)
        (self.sizes, self.plan) = (sizes, plan)
        let chip = metrics.chip
        strokes = plan.lines.indices.map { index in
            let line = plan.lines[index], label = plan.labels[index], width = input.boxes[index]
            return TopologyStroke(
                points: [CGPoint(line.start)] + line.curves.flatMap { [CGPoint($0.c1), CGPoint($0.c2), CGPoint($0.to)] },
                arrows: line.arrows.map { CGPoint($0.tip) }, right: line.arrows.map(\.right), dots: line.dots.map(CGPoint.init),
                box: CGRect(x: CGFloat(label.x) + (CGFloat(sizes.labelWidth) - width) / 2, y: CGFloat(label.y), width: width, height: chip)
            )
        }
        let width = 2 * metrics.reach
        reach = strokes.map { $0.path.strokedPath(StrokeStyle(lineWidth: width, lineCap: .round)) }
    }

    var size: CGSize { CGSize(width: CGFloat(plan.width), height: CGFloat(plan.height)) }

    func card(_ index: Int) -> CGRect { CGRect(origin: CGPoint(plan.hosts[index]), size: metrics.host) }

    func rows(_ index: Int) -> [CGRect] {
        let box = strokes[index].box, note = notes[index]
        return [box] + (note > 0 ? [CGRect(x: box.midX - note / 2, y: box.maxY, width: note, height: metrics.noteGap + metrics.note)] : [])
    }

    func label(_ index: Int) -> CGRect { rows(index).reduce(.null) { $0.union($1) } }

    func grip(_ index: Int) -> CGPoint {
        let card = card(index)
        return CGPoint(x: card.maxX, y: card.midY)
    }

    func grips(_ index: Int, at point: CGPoint) -> Bool {
        let grip = grip(index)
        return hypot(point.x - grip.x, point.y - grip.y) <= metrics.dot / 2 + metrics.halo
    }

    func place(_ item: TopologyItem) -> CGRect {
        switch item {
        case .host(let index): card(Int(index))
        case .link(let index): label(Int(index))
        }
    }

    func item(at point: CGPoint, above: [TopologyKey] = []) -> TopologyItem? {
        if let host = hosts.indices.first(where: { card($0).contains(point) }) { return .host(index: UInt32(host)) }
        if let label = links.indices.first(where: { rows($0).contains { $0.contains(point) } }) { return .link(index: UInt32(label)) }
        let near = { (index: Int) in reach[index].contains(point) }
        return (above.lazy.compactMap(links.firstIndex).first(where: near) ?? links.indices.last(where: near)).map { .link(index: UInt32($0)) }
    }
}

extension CGPoint {
    init(_ point: TopologyPoint) { self.init(x: CGFloat(point.x), y: CGFloat(point.y)) }
}

@MainActor final class TopologyLayout {
    fileprivate struct Input: Equatable {
        let hosts: [String]
        let links: [TopologyKey]
        let ends: [TopologyEnds]
        let notes: [CGFloat]
        let boxes: [CGFloat]
        let metrics: TopologyMetrics
    }

    private var input: Input?
    private var scene: TopologyScene?
    private(set) var before: [TopologyKey: TopologyStroke] = [:]
    private(set) var turn = 0

    func place(_ topology: Topology, theme: Theme) -> TopologyScene {
        let metrics = TopologyMetrics(theme)
        let sizes = topology.links.map { TopologyLabel.measure($0, theme: theme, metrics: metrics) }
        let input = Input(
            hosts: topology.hosts.map(\.id), links: topology.links.map(\.key), ends: topology.links.map(\.ends),
            notes: sizes.map(\.note), boxes: sizes.map(\.box), metrics: metrics
        )
        if let scene, input == self.input { return scene }
        let next = TopologyScene(input)
        before = scene.map { Dictionary(uniqueKeysWithValues: zip($0.links, $0.strokes)) } ?? [:]
        (self.input, scene) = (input, next)
        turn += 1
        return next
    }
}

extension TopologyLink {
    var tone: ThemeColorName? {
        switch (dot, state?.tone) {
        case (.alert, _), (_, .alert): .textAlert
        case (.warning, _), (_, .warning): .statusWarn
        default: nil
        }
    }
}
