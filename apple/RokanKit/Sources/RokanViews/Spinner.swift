// Progress indicator. Subscribe to SpinnerClock only while visible and allowed to animate.
// Eight identical spokes repeat every 45°. A quarter of that angle keeps six-step background ticks visible.
import RokanKit
import SwiftUI

public struct Spinner: View {
    static let degreesPerStep = 11.25

    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init() {}

    public static func animates(windowVisible: Bool, reduceMotion: Bool) -> Bool {
        windowVisible && !reduceMotion
    }

    public var body: some View {
        SpinnerSize(side: CGFloat(settings.theme.metrics.iconSmall)) {
            if Self.animates(windowVisible: window.visible, reduceMotion: reduceMotion) {
                Turning(symbol: symbol, clock: window.spinnerClock).id(ObjectIdentifier(window.spinnerClock))
            } else {
                symbol
            }
        }
    }

    private var symbol: some View {
        Image(icon: .spinner)
            .resizable()
            .scaledToFit()
            .accessibilityLabel(L("ui-in-progress"))
            .foregroundStyle(settings.theme.color(.textSecondary))
    }
}

private struct SpinnerSize: Layout {
    let side: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let size = proposal.width == proposal.height && proposal.width?.isFinite == true ? proposal.width ?? side : side
        return CGSize(width: size, height: size)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        subviews.first?.place(at: bounds.origin, proposal: ProposedViewSize(bounds.size))
    }
}

private struct Turning<Symbol: View>: View {
    let symbol: Symbol
    let clock: SpinnerClock

    var body: some View {
        symbol
            .rotationEffect(.degrees(Double(clock.step) * Spinner.degreesPerStep))
            .onAppear { clock.subscribe() }
            .onDisappear { clock.unsubscribe() }
    }
}
