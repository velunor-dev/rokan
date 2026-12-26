// Page identity changes outside the animation, so the outgoing view disappears immediately.
// A change of content inside a page enters the same way. The page around it already moves when it appears, so the shell
// hides its own entrance signal from the contents of the centre.
// Only the disclosure owns the entrance signal. Lazy rows mounted later by scrolling or a
// refresh see the settled value and never start their own appearance animation.
//
// A lazy expansion hands its rows to the surrounding lazy stack whenever it is settled, so scrolling to a row,
// dragging one out of its group and loading rows on demand work as in a flat list. Only a group that can animate its
// height leaves the stack, while it moves. The empty stack stays in place to notice the next toggle.
import RokanCore
import SwiftUI

extension Array {
    var indexed: LazyMapCollection<Indices, (offset: Int, element: Element)> {
        indices.lazy.map { ($0, self[$0]) }
    }
}

extension EnvironmentValues {
    @Entry var enteringPage = false
}

struct PageEntrance: ViewModifier {
    var terminal = false
    @ControlMotion private var motion
    @Environment(\.enteringPage) private var entering

    func body(content: Content) -> some View {
        let animation = motion.fadeIn(motion.tokens.page)
        let shown = !entering || animation == nil
        content
            .animation(animation) {
                $0.opacity(shown ? 1 : 0)
                    .offset(y: shown || terminal || motion.reduceMotion ? 0 : motion.tokens.offset)
            }
            .trackingTransition(shown)
    }
}

struct ContentChange<ID: Equatable>: ViewModifier {
    let id: ID
    @State private var shown: ID?
    @Environment(\.enteringPage) private var entering

    func body(content: Content) -> some View {
        content
            .environment(\.enteringPage, entering || shown != nil && shown != id)
            .onChange(of: id, initial: true) { shown = id }
    }
}

struct ContentEntrance<ID: Hashable>: ViewModifier {
    let id: ID

    func body(content: Content) -> some View {
        content.modifier(PageEntrance()).id(id).modifier(ContentChange(id: id))
    }
}

struct DisclosureCaret: View {
    let open: Bool
    let size: CGFloat
    @ControlMotion private var motion

    var body: some View {
        let icon = Image(icon: open ? .caretDown : .caretRight).glyph(size).accessibilityHidden(true)
        if motion.enabled {
            let tokens = motion.tokens
            icon.keyframeAnimator(initialValue: 0.0, trigger: open) { view, angle in
                view.rotationEffect(.degrees(angle))
            } keyframes: { _ in
                MoveKeyframe(open ? -90.0 : 90.0)
                LinearKeyframe(0.0, duration: open ? tokens.expand : tokens.collapse, timingCurve: tokens.enter.unitCurve)
            }
        } else {
            icon
        }
    }
}

private extension EnvironmentValues {
    @Entry var revealingRows = false
}

struct ExpansionRow: ViewModifier {
    let index: Int
    @Environment(\.revealingRows) private var revealing
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        content
            .opacity(revealing ? 0 : 1)
            .offset(y: revealing ? -motion.tokens.offset : 0)
            .transaction(value: revealing) { transaction in
                transaction.animation = motion.enter(motion.tokens.row)?.delay(motion.rowDelay(index))
            }
    }
}

private struct DisclosureHeight: Layout {
    var animatableData: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let size = subviews[0].sizeThatFits(proposal)
        return CGSize(width: size.width, height: size.height * animatableData)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews[0].place(at: bounds.origin, anchor: .topLeading, proposal: proposal)
    }
}

struct Expansion<Content: View>: View {
    let open: Bool
    var rows: Int?
    var alignment: HorizontalAlignment = .center
    var lazy = false
    @ViewBuilder let content: () -> Content
    @ControlMotion private var motion
    @State private var expanded: Bool?
    @State private var moving = false

    var body: some View {
        let large = (rows ?? 0) > Motion.heightLimit
        let animateHeight = motion.enabled && !large
        let visible = expanded ?? open
        let entering = open && !visible && motion.enabled
        let stagger = rows != nil && !large
        let flat = lazy && open && (!animateHeight || visible && !moving)
        VStack(spacing: 0) {
            if !flat && (open || animateHeight && (visible || moving)) {
                DisclosureHeight(animatableData: visible || !animateHeight ? 1 : 0) {
                    VStack(alignment: alignment, spacing: 0, content: content)
                        .environment(\.revealingRows, entering && stagger)
                        .animation(motion.enter(open ? motion.tokens.row : motion.collapseFade)) {
                            $0.opacity(visible || entering && stagger ? 1 : 0)
                                .offset(y: entering && !stagger && !large ? -motion.tokens.offset : 0)
                        }
                        .allowsHitTesting(open)
                        .disabled(!open)
                        .accessibilityHidden(!open)
                }
                .clipped()
            }
        }
        .trackingTransition(expanded)
        .onChange(of: open, initial: true) { previous, next in
            guard previous != next && motion.enabled else {
                expanded = next
                moving = false
                return
            }
            moving = animateHeight
            let duration = next ? motion.tokens.expand : motion.tokens.collapse
            withAnimation(animateHeight ? motion.enter(duration) : nil, completionCriteria: .removed) {
                expanded = next
            } completion: {
                if expanded == next { moving = false }
            }
        }
        if flat {
            content().animation(motion.enter(motion.tokens.row)) { $0.opacity(entering ? 0 : 1) }
        }
    }
}
