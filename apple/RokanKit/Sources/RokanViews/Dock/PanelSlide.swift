// Slides a side or bottom panel when the user opens, closes, maximizes or restores it. The stage animates only if
// the place around it (page, area, centre minimum, no splitter drag) is the same as before, so window
// resizing, navigation and the first appearance move at once. A pass that sees a new target still draws the old
// stage; onChange then starts the slide before the frame is committed, which keeps the outgoing content mounted.
//
// While a slide runs, `span` holds the smallest and largest stage it touched. The panel is laid out once at the
// largest and only clipped, and the owner can hold the centre at the size left by the smallest. Reversing widens
// the span, never resets it. The container stays in the tree at zero size so that its size can animate from there.
//
// Every frame of a slide is laid out on whole pixels. A scroll view beside the panel would otherwise keep the last
// fraction as its scroll offset and stay blurred at rest.
//
// A leading panel over a rail and the bottom panel keep their inner origin and are revealed; the others move with
// their inner edge. A leaving panel counts as gone: it gives up the keyboard focus at once and marks no alert as seen.
//
// A panel that leaves because nothing is selected has already lost what it showed. SwiftUI updates the views it hosts
// before it draws, so Leaving then still finds the last picture in the layers and keeps it on top until the slide ends.
import RokanCore
import RokanKit
import SwiftUI

extension EnvironmentValues {
    @Entry var closedPanel = false
}

enum PanelStage: Int, Comparable {
    case closed, open, maximized

    static func < (a: Self, b: Self) -> Bool { a.rawValue < b.rawValue }
}

struct PanelPlace: Equatable {
    var page = ""
    var area: CGSize
    var centerMin = CGSize.zero
    var dragging = false
}

struct PanelSlide {
    struct Target: Equatable {
        let stage: PanelStage
        let place: PanelPlace
    }

    fileprivate var shown: Target?
    fileprivate var running: ClosedRange<PanelStage>?
    fileprivate var turn = 0

    fileprivate func holds(_ target: Target) -> Bool {
        shown.map { $0.stage == target.stage || $0.place == target.place } == true
    }

    fileprivate func stage(_ target: Target) -> PanelStage {
        holds(target) ? shown?.stage ?? target.stage : target.stage
    }

    func span(_ target: Target) -> ClosedRange<PanelStage> {
        let stage = stage(target)
        return holds(target) ? running ?? stage...stage : stage...stage
    }
}

struct SlidingPanel<Content: View>: View {
    let dock: Dock
    let target: PanelSlide.Target
    var emptied = false
    @Binding var slide: PanelSlide
    let extent: (PanelStage) -> CGFloat
    @ViewBuilder let content: (PanelStage) -> Content
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @ControlMotion private var motion

    var body: some View {
        let high = slide.span(target).upperBound
        let shown = extent(slide.stage(target)), full = extent(high)
        let leaving = target.stage == .closed && high != .closed
        let vertical = dock != .bottom
        let hidden = dock == .leading && extent(.closed) == 0
        ZStack {
            if full > 0 {
                content(high)
                    .frame(width: vertical ? full : nil, height: vertical ? nil : full)
                    .allowsHitTesting(!leaving)
                    .accessibilityHidden(leaving)
                    .environment(\.closedPanel, target.stage == .closed)
                    .overlay { Leaving(leaving: leaving, emptied: emptied).allowsHitTesting(false).accessibilityHidden(true) }
                    .transition(.identity)
            }
        }
        .modifier(PanelExtent(extent: shown, rest: shown, vertical: vertical, scale: displayScale, alignment: hidden ? .topTrailing : .topLeading))
        .clipped()
        .overlay(alignment: dock == .leading ? .trailing : .leading) {
            if vertical && full > 0 {
                settings.theme.color(.separator).frame(width: CGFloat(settings.theme.metrics.separator) / displayScale)
            }
        }
        .onChange(of: target, initial: true) { old, new in
            let animation = motion.enter(new.stage > old.stage ? motion.tokens.page : motion.tokens.collapse)
            guard slide.shown != nil, old.stage != new.stage, old.place == new.place, let animation else {
                if old.place.page != new.place.page || old.place.area != new.place.area || old.stage != new.stage { slide.running = nil }
                slide.shown = new
                return
            }
            let from = slide.running ?? old.stage...old.stage
            slide.running = min(from.lowerBound, new.stage)...max(from.upperBound, new.stage)
            slide.turn += 1
            let turn = slide.turn
            withAnimation(animation, completionCriteria: .removed) {
                slide.shown = new
            } completion: {
                if slide.turn == turn { slide.running = nil }
            }
        }
        .trackingTransition(slide.shown?.stage)
    }
}

private struct PanelExtent: ViewModifier, Animatable {
    var extent: CGFloat
    let rest: CGFloat
    let vertical: Bool
    let scale: CGFloat
    let alignment: Alignment

    nonisolated var animatableData: CGFloat {
        get { extent }
        set { extent = newValue }
    }

    func body(content: Content) -> some View {
        let extent = extent == rest ? rest : (extent * scale).rounded() / scale
        content.frame(width: vertical ? extent : nil, height: vertical ? nil : extent, alignment: alignment)
    }
}

private struct Leaving: NSViewRepresentable {
    let leaving: Bool
    let emptied: Bool

    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        view.wantsLayer = true
        return view
    }

    func updateNSView(_ view: NSView, context: Context) {
        if !leaving || !emptied {
            view.layer?.contents = nil
        } else if view.layer?.contents == nil {
            view.layer?.contents = picture(under: view)
        }
        guard leaving, let window = view.window, let focused = window.firstResponder as? NSView else { return }
        let frame = focused.convert(focused.visibleRect, to: view)
        if view.bounds.contains(CGPoint(x: frame.midX, y: frame.midY)) { window.makeFirstResponder(nil) }
    }

    private func picture(under view: NSView) -> CGImage? {
        guard let window = view.window, let root = window.contentView, let layer = root.layer else { return nil }
        let (area, scale) = (layer.convert(view.bounds, from: view.layer), window.backingScaleFactor)
        guard let context = CGContext(
            data: nil, width: Int((area.width * scale).rounded()), height: Int((area.height * scale).rounded()), bitsPerComponent: 8, bytesPerRow: 0,
            space: window.colorSpace?.cgColorSpace ?? CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedFirst.rawValue
        ) else { return nil }
        context.scaleBy(x: scale, y: scale)
        if layer.contentsAreFlipped() {
            context.translateBy(x: 0, y: area.height)
            context.scaleBy(x: 1, y: -1)
        }
        context.translateBy(x: -area.minX, y: -area.minY)
        layer.render(in: context)
        return context.makeImage()
    }
}
