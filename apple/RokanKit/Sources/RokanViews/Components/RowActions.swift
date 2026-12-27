// Keep the layout and keyboard focus stable while the actions appear. Only the
// entrance travels. AppKit reuses buttons, so an interrupted exit must not hide a new binding.
import RokanCore
import RokanKit
import SwiftUI

extension View {
    func rowActions(_ visible: Bool) -> some View {
        modifier(RowActions(visible: visible))
    }
}

private struct RowActions: ViewModifier {
    let visible: Bool
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        let tokens = motion.tokens
        content
            .modifier(Reveal(distance: visible ? tokens.offset : 0, animatableData: visible ? 1 : 0))
            .trackingTransition(visible)
            .animation(visible ? motion.enter(tokens.rowAction) : motion.exit(tokens.press), value: visible)
            .allowsHitTesting(visible)
            .accessibilityHidden(!visible)
    }

    private struct Reveal: ViewModifier, Animatable {
        let distance: Double
        var animatableData: Double

        func body(content: Content) -> some View {
            content.opacity(animatableData).offset(x: distance * (1 - animatableData))
        }
    }
}

class RowActionButton: NSButton {
    private var shownAction: Bool?

    func show(icon: Icon, label: String, theme: Theme) {
        setRokanTooltip(label, theme: theme)
        setAccessibilityLabel(label)
        imagePosition = .imageOnly
        image = .icon(icon, size: CGFloat(theme.metrics.iconSmall))
        contentTintColor = theme.nsColor(.textSecondary)
        paint(fill: nil, theme: theme)
    }

    func show(title: String, theme: Theme) {
        setRokanTooltip(nil, theme: theme)
        setAccessibilityLabel(title)
        image = nil
        imagePosition = .noImage
        attributedTitle = NSAttributedString(
            string: title, attributes: [.font: theme.font(.small), .foregroundColor: theme.nsColor(.textEmphasis)]
        )
        paint(fill: .control, theme: theme)
    }

    private func paint(fill: ThemeColorName?, theme: Theme) {
        if fill != nil { wantsLayer = true }
        layer?.backgroundColor = fill.map { theme.nsColor($0).cgColor }
        layer?.borderColor = theme.nsColor(.border).cgColor
        layer?.borderWidth = fill == nil ? 0 : CGFloat(theme.metrics.separator)
        layer?.cornerRadius = CGFloat(theme.metrics.radius)
    }

    func resetAction() {
        layer?.removeAnimation(forKey: "rowAction")
        shownAction = nil
        alphaValue = 1
        isHidden = true
    }

    func showAction(_ show: Bool) {
        guard shownAction != show else { return }
        let initial = shownAction == nil
        shownAction = show
        guard !initial, let table = enclosingScrollView?.documentView as? MenuTableView,
              let effect = table.actionMotion?.rowAction(show: show) else {
            layer?.removeAnimation(forKey: "rowAction")
            alphaValue = 1
            isHidden = !show
            return
        }
        wantsLayer = true
        if !isHidden, let opacity = layer?.presentation()?.opacity {
            (effect.animations?.first as? CABasicAnimation)?.fromValue = opacity
        }
        isHidden = false
        alphaValue = show ? 1 : 0
        CATransaction.begin()
        if !show {
            CATransaction.setCompletionBlock { [weak self] in
                Task { @MainActor in
                    guard let self, self.shownAction == false, self.layer?.animation(forKey: "rowAction") == nil else { return }
                    self.isHidden = true
                }
            }
        }
        layer?.add(effect, forKey: "rowAction")
        CATransaction.commit()
    }
}
