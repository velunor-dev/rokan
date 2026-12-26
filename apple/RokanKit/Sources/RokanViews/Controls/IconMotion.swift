// Leave the original SwiftUI glyph in charge of layout and resting pixels. Only mount
// the part layers for the lifetime of a pointer-triggered act. AppKit coordinates here
// are unflipped, so down and clockwise have the opposite sign to the shared data.
import RokanCore
import RokanKit
import SwiftUI

extension View {
    @ViewBuilder func hoverAct(_ icon: Icon?, size: CGFloat, color: ThemeColorName, hovering: Bool, motion: Motion) -> some View {
        if let icon {
            modifier(IconHover(icon: icon, size: size, color: color, hovering: hovering, motion: motion))
        } else {
            self
        }
    }
}

private struct IconHover: ViewModifier {
    let icon: Icon
    let size: CGFloat
    let color: ThemeColorName
    let hovering: Bool
    let motion: Motion
    @Environment(SettingsStore.self) private var settings
    @Environment(\.isEnabled) private var enabled
    @State private var run: UUID?

    func body(content: Content) -> some View {
        let allowed = enabled && motion.enabled
        content
            .opacity(run == nil ? 1 : 0)
            .overlay {
                if let run {
                    IconLayers(icon: icon, size: size, motion: motion, tint: settings.theme.nsColor(color)) {
                        if self.run == run { self.run = nil }
                    }
                    .id(run)
                    .allowsHitTesting(false)
                    .accessibilityHidden(true)
                    .transition(.identity)
                }
            }
            .onChange(of: hovering) {
                if hovering && allowed && run == nil { run = UUID() }
            }
            .onChange(of: allowed) { if !allowed { run = nil } }
            .onDisappear { run = nil }
    }
}

struct IconLayers: NSViewRepresentable {
    let icon: Icon
    let size: CGFloat
    let motion: Motion
    let tint: NSColor
    let finish: @MainActor () -> Void

    final class Canvas: NSView {
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
    }

    private static var cache: [Icon: [(IconPart, NSImage)]] = [:]

    func makeNSView(context: Context) -> Canvas {
        let bounds = CGRect(x: 0, y: 0, width: size, height: size)
        let view = Canvas(frame: bounds)
        view.wantsLayer = true
        if Self.cache[icon] == nil {
            Self.cache[icon] = iconMotion(icon: icon).map { ($0, NSImage(data: $0.svg)!) }
        }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        CATransaction.setCompletionBlock { [finish] in Task { @MainActor in finish() } }
        let start = CACurrentMediaTime()
        for (part, image) in Self.cache[icon]! {
            let layer = CALayer()
            layer.anchorPoint = CGPoint(x: part.anchorX, y: 1 - part.anchorY)
            layer.frame = bounds
            let mask = CALayer()
            mask.frame = bounds
            mask.contents = image.layerContents(forContentsScale: context.environment.displayScale * size / image.size.width)
            layer.mask = mask
            view.layer?.addSublayer(layer)
            if part.frames.count > 1 {
                play(part.frames, on: layer, start: start, unit: size / image.size.width)
            }
        }
        CATransaction.commit()
        return view
    }

    func updateNSView(_ view: Canvas, context: Context) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for layer in view.layer?.sublayers ?? [] { layer.backgroundColor = tint.cgColor }
        CATransaction.commit()
    }

    private func play(_ frames: [IconFrame], on layer: CALayer, start: CFTimeInterval, unit: CGFloat) {
        let delay = frames[0].time
        let duration = frames.last!.time - delay
        let times = frames.map { NSNumber(value: ($0.time - delay) / duration) }
        let curves = frames.dropFirst().map { $0.curve.timingFunction }
        func animate(_ key: String, _ field: KeyPath<IconFrame, Double>, factor: Double = 1) {
            guard frames.dropFirst().contains(where: { $0[keyPath: field] != frames[0][keyPath: field] }) else { return }
            guard let animation = motion.keyframes(key) else { return }
            animation.values = frames.map { $0[keyPath: field] * factor }
            animation.keyTimes = times
            animation.timingFunctions = curves
            animation.duration = duration
            animation.beginTime = start + delay
            animation.fillMode = .backwards
            layer.add(animation, forKey: key)
        }
        animate("transform.translation.x", \.x, factor: unit)
        animate("transform.translation.y", \.y, factor: -unit)
        animate("transform.rotation.z", \.degrees, factor: -.pi / 180)
        animate("transform.scale.x", \.scaleX)
        animate("transform.scale.y", \.scaleY)
        animate("opacity", \.opacity)
    }
}
