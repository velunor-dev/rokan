// Short layer effects skip inactive windows and Reduce Motion. Apply the window rate
// to both groups and their children before adding them to a layer.
// Mock shots wait for explicit layer effects and SwiftUI transition completions. System
// carets, live plots and other periodic updates need not stop for a transition to finish.
// A cell added to a table has no layer until the next display, so request one before animating its entrance.
import QuartzCore
import RokanCore
import RokanKit
import SwiftUI

extension Motion {
    private func layerAnimation<A: CAAnimation>(_ make: @autoclosure () -> A) -> A? {
        guard enabled else { return nil }
        let animation = make()
        animation.preferredFrameRateRange = policy.range
        #if canImport(RokanMock)
        animation.setValue(true, forKey: "rokanTransition")
        #endif
        return animation
    }

    func basic(_ keyPath: String) -> CABasicAnimation? {
        layerAnimation(CABasicAnimation(keyPath: keyPath))
    }

    func keyframes(_ keyPath: String) -> CAKeyframeAnimation? {
        layerAnimation(CAKeyframeAnimation(keyPath: keyPath))
    }

    func rowAction(show: Bool) -> CAAnimationGroup? {
        guard let group = layerAnimation(CAAnimationGroup()), let opacity = basic("opacity") else { return nil }
        group.duration = show ? tokens.rowAction : tokens.press
        group.timingFunction = (show ? tokens.enter : tokens.exit).timingFunction
        opacity.duration = group.duration
        opacity.fromValue = show ? 0 : 1
        opacity.toValue = show ? 1 : 0
        group.animations = [opacity]
        if show, let shift = basic("transform.translation.x") {
            shift.duration = group.duration
            shift.fromValue = tokens.offset
            shift.toValue = 0
            group.animations?.append(shift)
        }
        return group
    }

    func rowEntrance(_ index: Int, fadeOnly: Bool) -> CAAnimationGroup? {
        guard let group = layerAnimation(CAAnimationGroup()), let opacity = basic("opacity") else { return nil }
        opacity.duration = tokens.row
        opacity.fromValue = 0
        opacity.toValue = 1
        group.animations = [opacity]
        if !fadeOnly, let move = basic("transform.translation.y") {
            move.duration = tokens.row
            move.fromValue = -tokens.offset
            move.toValue = 0
            group.animations?.append(move)
            group.beginTime = CACurrentMediaTime() + rowDelay(index)
            group.fillMode = .backwards
        }
        group.duration = tokens.row
        group.timingFunction = tokens.enter.timingFunction
        return group
    }

    func slide(keyPath: String) -> CASpringAnimation? {
        guard let spring = layerAnimation(CASpringAnimation(keyPath: keyPath)) else { return nil }
        spring.mass = tokens.slideMass
        spring.stiffness = tokens.slideStiffness
        spring.damping = tokens.slideDamping
        spring.duration = spring.settlingDuration
        return spring
    }
}

extension NSTableView {
    func changeRows(removing removed: IndexSet, inserting inserted: IndexSet, motion: Motion, slide: Bool, retire: (NSTableRowView) -> Void) {
        NSAnimationContext.runAnimationGroup { context in
            let tokens = motion.tokens
            context.duration = slide ? (inserted.isEmpty ? tokens.collapse : tokens.expand) : 0
            if slide {
                context.timingFunction = tokens.enter.timingFunction
                enumerateAvailableRowViews { view, row in
                    guard removed.contains(row) else { return }
                    retire(view)
                    for cell in view.cells {
                        guard let fade = motion.basic("opacity") else { return }
                        fade.fromValue = cell.layer?.presentation()?.opacity ?? 1
                        fade.toValue = 0
                        fade.duration = motion.collapseFade
                        fade.fillMode = .forwards
                        fade.isRemovedOnCompletion = false
                        fade.timingFunction = tokens.enter.timingFunction
                        cell.layer?.add(fade, forKey: "collapse")
                    }
                }
            }
            beginUpdates()
            if !removed.isEmpty { removeRows(at: removed, withAnimation: slide ? .slideUp : []) }
            if !inserted.isEmpty { insertRows(at: inserted, withAnimation: slide ? .slideDown : []) }
            endUpdates()
        }
    }

    func foldRows(removing removed: IndexSet, inserting inserted: IndexSet, motion: Motion, update: () -> Void) {
        let slide = motion.enabled && max(removed.count, inserted.count) <= Motion.heightLimit
        changeRows(removing: removed, inserting: inserted, motion: motion, slide: slide) { ($0 as? HostRowView)?.retired = true }
        update()
        if motion.enabled && !inserted.isEmpty { revealRows(inserted, motion: motion, fadeOnly: !slide) }
    }

    func revealRows(_ rows: IndexSet, motion: Motion, fadeOnly: Bool) {
        layoutSubtreeIfNeeded()
        enumerateAvailableRowViews { view, row in
            guard let run = rows.rangeView.first(where: { $0.contains(row) }) else { return }
            for cell in view.cells {
                guard let entrance = motion.rowEntrance(row - run.lowerBound, fadeOnly: fadeOnly) else { return }
                cell.wantsLayer = true
                cell.layer?.add(entrance, forKey: "expand")
            }
        }
    }
}

extension NSView {
    func stopRowMotion() {
        for key in ["collapse", "expand"] { layer?.removeAnimation(forKey: key) }
    }
}

extension NSTableRowView {
    fileprivate var cells: [NSView] {
        (0..<numberOfColumns).compactMap { view(atColumn: $0) as? NSView }.filter { $0.alphaValue > 0 }
    }
}

@MainActor public enum ShotMotion {
    #if canImport(RokanMock)
    public static var active = false
    public fileprivate(set) static var pending = 0

    public static func animating(_ layer: CALayer?) -> Bool {
        guard let layer, !layer.isHidden else { return false }
        for key in layer.animationKeys() ?? [] {
            guard let animation = layer.animation(forKey: key),
                  animation.value(forKey: "rokanTransition") != nil || key == "turn" || key == "hover" else { continue }
            if animation.isRemovedOnCompletion ||
                layer.convertTime(CACurrentMediaTime(), from: nil) < animation.beginTime + animation.duration { return true }
        }
        return animating(layer.mask) || layer.sublayers?.contains(where: animating) == true
    }
    #else
    static let active = false
    #endif
}

extension View {
    @MainActor func trackingTransition(_ value: some Equatable) -> some View {
        #if canImport(RokanMock)
        transaction(value: value) { transaction in
            guard ShotMotion.active else { return }
            ShotMotion.pending += 1
            transaction.addAnimationCompletion(criteria: .removed) { ShotMotion.pending -= 1 }
        }
        #else
        self
        #endif
    }
}
