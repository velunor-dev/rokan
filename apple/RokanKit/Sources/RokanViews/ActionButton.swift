// Shared action feedback. An empty error means the reason is shown elsewhere. Keep the button's width stable
// across states and constrain the reason to the proposal even if the uncompressed title expands the bounds.
// Fixed-height callers still need the full reason in help and accessibility text.
//
// Scope the spinner delay to one busy interval so cancellation cannot leak into the next. Use caller-timed
// success for item-specific feedback and keep failures above success in both visual and spoken state.
import RokanCore
import RokanKit
import SwiftUI

public struct ActionButton: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(\.clock) private var clock
    @State private var success = false
    private let title: String
    private let icon: Icon?
    private let identifier: String
    private let role: ButtonRole?
    private let busy: Bool
    private let error: String?
    let succeeded: Int
    let showsSuccess: Bool
    private let wrapsReason: Bool
    private let action: @MainActor () -> Void

    public init(
        _ titleID: String,
        icon: Icon?,
        identifier: String,
        role: ButtonRole? = nil,
        busy: Bool,
        error: String?,
        succeeded: Int = 0,
        showsSuccess: Bool = false,
        wrapsReason: Bool = true,
        action: @escaping @MainActor () -> Void
    ) {
        self.init(
            title: L(titleID), icon: icon, identifier: identifier, role: role, busy: busy, error: error, succeeded: succeeded,
            showsSuccess: showsSuccess, wrapsReason: wrapsReason, action: action
        )
    }

    public init(
        title: String,
        icon: Icon?,
        identifier: String,
        role: ButtonRole? = nil,
        busy: Bool,
        error: String?,
        succeeded: Int = 0,
        showsSuccess: Bool = false,
        wrapsReason: Bool = true,
        action: @escaping @MainActor () -> Void
    ) {
        self.title = title
        self.icon = icon
        self.identifier = identifier
        self.role = role
        self.busy = busy
        self.error = error
        self.succeeded = succeeded
        self.showsSuccess = showsSuccess
        self.wrapsReason = wrapsReason
        self.action = action
    }

    public static func showsSpinner(busyFor: Duration) -> Bool {
        busyFor >= .milliseconds(300)
    }

    static func stateValue(busy: Bool, success: Bool, error: String?) -> String {
        busy ? L("ui-in-progress") : error != nil ? L("ui-failed") : success ? L("ui-state-succeeded") : ""
    }

    public var body: some View {
        let theme = settings.theme
        let font = Font(theme.font(.body))
        ReasonLayout(spacing: theme.spacing(2), wraps: wrapsReason) {
            Button(role: role, action: action) {
                Group {
                    if busy {
                        BusySlot { label(spinning: $0) }
                    } else {
                        label(spinning: false)
                    }
                }
                .font(font)
            }
            .disabled(busy)
            .accessibilityLabel(title)
            .accessibilityIdentifier(identifier)
            .accessibilityValue(Self.stateValue(busy: busy, success: success || showsSuccess, error: error))
            if let error, !error.isEmpty {
                ErrorText(text: error)
                    .lineLimit(wrapsReason ? nil : 1)
                    .rokanTooltip(wrapsReason ? "" : error, when: .truncated)
            }
        }
        .onChange(of: succeeded) { success = true }
        .task(id: success ? succeeded : nil) {
            guard success else { return }
            try? await clock.sleep(for: .milliseconds(1200))
            guard !Task.isCancelled else { return }
            success = false
        }
    }

    @ViewBuilder private func label(spinning: Bool) -> some View {
        let theme = settings.theme
        let size = CGFloat(theme.metrics.icon)
        if icon == nil {
            Text(title)
                .opacity(spinning || error != nil || success || showsSuccess ? 0 : 1)
                .overlay { mark(spinning: spinning).frame(width: size, height: size) }
        } else {
            HStack(spacing: theme.spacing(1)) {
                Color.clear.overlay { mark(spinning: spinning) }.frame(width: size, height: size)
                Text(title)
            }
        }
    }

    private func mark(spinning: Bool) -> some View {
        Group {
            if spinning {
                Spinner()
            } else if error != nil {
                Image(icon: .warningFill)
                    .resizable()
                    .scaledToFit()
                    .foregroundStyle(settings.theme.color(.statusAlert))
            } else if success || showsSuccess {
                Image(icon: .check)
                    .resizable()
                    .scaledToFit()
                    .foregroundStyle(settings.theme.color(.statusOk))
            } else if let icon {
                Image(icon: icon)
                    .resizable()
                    .scaledToFit()
            }
        }
        .accessibilityHidden(true)
        .allowsHitTesting(false)
    }
}

private struct ReasonLayout: Layout {
    let spacing: CGFloat
    let wraps: Bool

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        frames(width: proposal.width, subviews).reduce(CGRect.zero) { $0.union($1) }.size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let width = min(bounds.width, proposal.width ?? bounds.width)
        for (subview, frame) in zip(subviews, frames(width: width, subviews)) {
            subview.place(at: CGPoint(x: bounds.minX + frame.minX, y: bounds.minY + frame.minY), proposal: ProposedViewSize(frame.size))
        }
    }

    private func frames(width: CGFloat?, _ subviews: Subviews) -> [CGRect] {
        let button = subviews[0].sizeThatFits(.unspecified)
        guard subviews.count > 1 else { return [CGRect(origin: .zero, size: button)] }
        let line = subviews[1].sizeThatFits(.unspecified)
        let room = (width ?? .infinity) - button.width - spacing
        if line.width <= room || !wraps {
            let shown = max(min(line.width, room), 0)
            let height = max(button.height, line.height)
            return [
                CGRect(x: 0, y: (height - button.height) / 2, width: button.width, height: button.height),
                CGRect(x: button.width + spacing, y: (height - line.height) / 2, width: shown, height: line.height),
            ]
        }
        let wrapped = subviews[1].sizeThatFits(ProposedViewSize(width: width, height: nil))
        return [
            CGRect(origin: .zero, size: button),
            CGRect(x: 0, y: button.height + spacing, width: wrapped.width, height: wrapped.height),
        ]
    }
}

private struct BusySlot<Label: View>: View {
    @ViewBuilder let label: (Bool) -> Label
    @State private var spinning = false

    var body: some View {
        label(spinning)
            .task {
                let start = ContinuousClock.now
                try? await Task.sleep(for: .milliseconds(300))
                guard !Task.isCancelled else { return }
                spinning = ActionButton.showsSpinner(busyFor: .now - start)
            }
    }
}
