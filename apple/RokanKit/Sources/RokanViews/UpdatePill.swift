// The update button in the top bar. What it shows and whether it is hidden is decided once, by `updateButton` in the
// shared core; this file only turns Sparkle's state into its stage and draws the answer. `newer` outlives a check or a
// failure, which carry no version, so the button stays while either is on screen.
// The hide button floats over the outer top right corner, shown on hover or keyboard focus. The hover area is grown to
// hold it, so moving onto it keeps it shown. VoiceOver gets the same action on the button itself.
import RokanCore
import RokanKit
import SwiftUI

extension UpdateState {
    var stage: UpdateStage? {
        switch self {
        case .idle, .upToDate, .unsupported: nil
        case .checking: .checking
        case .available: .available
        case .downloading: .downloading(percent: nil)
        case .ready: .ready
        case .failed: .failed
        }
    }
}

extension UpdateChecking {
    func button(hidden: HiddenUpdate?) -> RokanCore.UpdateButton? {
        state.stage.flatMap { updateButton(stage: $0, version: state.version ?? newer, hidden: hidden) }
    }
}

struct UpdatePill: View {
    private enum Part { case install, hide }

    let update: RokanCore.UpdateButton
    let titled: Bool
    let press: @MainActor () -> Void
    let hide: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @FocusState private var focus: Part?

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let reach = theme.spacing(0)
        let side = CGFloat(metrics.icon)
        Button(action: press) {
            HStack(spacing: theme.spacing(1)) {
                Group {
                    if update.busy {
                        Spinner()
                    } else {
                        Image(icon: .arrowUp).glyph(side).foregroundStyle(theme.color(.statusInfo))
                    }
                }
                .frame(width: side, height: side)
                .accessibilityHidden(true)
                if titled { Text(verbatim: update.title) }
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
        .disabled(update.busy)
        .focused($focus, equals: .install)
        .accessibilityLabel(update.label)
        .accessibilityValue(update.value)
        .accessibilityAction(named: L("ui-update-hide"), hide)
        .rokanTooltip(update.help)
        .accessibilityHint(update.help == update.label ? "" : update.help)
        .accessibilityIdentifier("topbar-update")
        .padding([.top, .trailing], reach)
        .overlay(alignment: .topTrailing) {
            Button(action: hide) {
                Image(icon: .x).glyph(CGFloat(metrics.iconSmall) - reach)
                    .foregroundStyle(theme.color(.textSecondary))
                    .frame(width: side, height: side)
                    .background(theme.color(.panelRaised), in: Circle())
                    .overlay { Circle().strokeBorder(theme.color(.border), lineWidth: CGFloat(metrics.separator)) }
                    .contentShape(Circle())
            }
            .buttonStyle(PressStyle(icon: true))
            .focused($focus, equals: .hide)
            .focusRing(focus == .hide, theme: theme, radius: side / 2)
            .accessibilityLabel(L("ui-update-hide"))
            .rokanTooltip(L("ui-update-hide"))
            .accessibilityIdentifier("topbar-update-hide")
            .rowActions(hovering || focus != nil)
        }
        .contentShape(Rectangle())
        .onHover { hovering = $0 }
        .padding([.top, .trailing], -reach)
    }
}
