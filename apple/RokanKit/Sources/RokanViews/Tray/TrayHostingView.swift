// Both status panels resolve Reduce Motion in their own SwiftUI environment. Their windows own
// focus and event delivery. Scale about the status button without changing the hosting view's frame.
import RokanKit
import SwiftUI

public final class TrayHostingView: NSHostingView<AnyView> {
    private let state = WindowState()
    private var trigger: CGFloat?
    private var motion: Motion?
    private weak var model: AppModel?

    convenience init(panel: some View, model: AppModel) {
        self.init(rootView: AnyView(EmptyView()))
        self.model = model
        wantsLayer = true
        rootView = AnyView(panel
            .modifier(TrayPolicy { [weak self] motion in
                self?.motion = motion
                self?.enterIfReady()
            })
            .modifier(MotionSetting())
            .focusRings()
            .environment(model.settings)
            .environment(state))
    }

    public func appear(at x: CGFloat) {
        guard let window else { return }
        state.watchMotion(of: window)
        trigger = x
        enterIfReady()
    }

    private func enterIfReady() {
        guard let x = trigger, let motion, let window else { return }
        trigger = nil
        let policy = MotionPolicy(visible: window.isVisible, active: NSApp.isActive, key: window.isKeyWindow, panel: true)
        guard policy == .focused else { return }
        if !motion.reduceMotion { transform(motion, x: x, entering: true) }
        window.alphaValue = 0
        NSAnimationContext.runAnimationGroup { context in
            context.duration = motion.reduceMotion ? motion.tokens.reducedFade : motion.tokens.appearOpacity
            context.timingFunction = motion.tokens.enter.timingFunction
            window.animator().alphaValue = 1
        }
    }

    public func disappear(at x: CGFloat, completion: @escaping @MainActor () -> Void) {
        trigger = nil
        guard let window, let motion, motion.enabled, MotionPolicy(window: window) == .focused,
              model?.lockedNow == false else { return completion() }
        transform(motion, x: x, entering: false)
        NSAnimationContext.runAnimationGroup { context in
            context.duration = motion.tokens.disappear
            context.timingFunction = motion.tokens.exit.timingFunction
            window.animator().alphaValue = 0
        } completionHandler: {
            MainActor.assumeIsolated { completion() }
        }
    }

    private func transform(_ motion: Motion, x: CGFloat, entering: Bool) {
        guard let layer, let animation = motion.basic("transform") else { return }
        let tokens = motion.tokens
        let scale = entering ? tokens.appearScale : motion.retreatScale
        let dx = (x - layer.position.x) * (1 - scale)
        let dy = (frame.maxY - layer.position.y) * (1 - scale) + tokens.offset / (entering ? 1 : 2)
        let small = CATransform3DScale(CATransform3DMakeTranslation(dx, dy, 0), scale, scale, 1)
        animation.duration = entering ? tokens.appearTransform : tokens.disappear
        animation.timingFunction = (entering ? tokens.enter : tokens.exit).timingFunction
        animation.fromValue = entering ? small : layer.presentation()?.transform ?? CATransform3DIdentity
        animation.toValue = entering ? CATransform3DIdentity : small
        animation.isRemovedOnCompletion = entering
        animation.fillMode = .forwards
        layer.add(animation, forKey: "popup")
    }
}

private struct TrayPolicy: ViewModifier {
    let set: (Motion) -> Void
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        content.onChange(of: motion, initial: true) { set(motion) }
    }
}
