// Forward controls. Measure the row at its full width, which ForwardsPage keeps for it.
import RokanCore
import RokanKit
import SwiftUI

struct ForwardsToolbar: View {
    let model: ForwardsPageModel
    let measured: @MainActor (CGFloat) -> Void
    @Environment(SettingsStore.self) private var settings

    static func title(_ scope: ForwardScope) -> String {
        switch scope {
        case .all: L("ui-forwards-scope-all")
        case .running: L("ui-forwards-scope-running")
        case .stopped: L("ui-forwards-scope-stopped")
        case .failed: L("ui-forwards-scope-failed")
        }
    }

    static func identifier(_ scope: ForwardScope) -> String {
        switch scope {
        case .all: "forwards-chip-all"
        case .running: "forwards-chip-running"
        case .stopped: "forwards-chip-stopped"
        case .failed: "forwards-chip-failed"
        }
    }

    static func newButton(_ model: ForwardsPageModel, identifier: String) -> some View {
        ActionButton("ui-forward-new", icon: .plus, identifier: identifier, busy: false, error: nil) {
            model.newForward()
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
    }

    var body: some View {
        row
            .background {
                row
                    .fixedSize()
                    .hidden()
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { measured($0) }
            }
    }

    private var row: some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            Text(L("ui-nav-forwards"))
                .font(Font(theme.font(.title)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .accessibilityIdentifier("forwards-title")
            SegControl(
                labelID: "ui-panel-filter",
                choices: model.chips.map { chip in
                    Choice(value: chip.scope, title: Self.title(chip.scope), identifier: Self.identifier(chip.scope), detail: "\(chip.count)")
                },
                selected: model.forwards.snapshot.filter.scope, pick: model.choose
            )
            .fixedSize()
            Spacer(minLength: theme.spacing(2))
            Self.newButton(model, identifier: "forwards-new")
            RokanMenu {
                MenuEntry(title: L("ui-forwards-start-all"), icon: .play, enabled: model.canStartAll, identifier: "forwards-start-all") {
                    Task { await model.startAll() }
                }
                MenuEntry(title: L("ui-forwards-stop-all") + "…", icon: .stop, enabled: model.canStopAll, danger: true, identifier: "forwards-stop-all") { Task { await model.stopAll() } }
            } label: {
                Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).frame(width: CGFloat(theme.metrics.h32), height: CGFloat(theme.metrics.h32))
            }
            .frame(width: CGFloat(theme.metrics.h32))
            .accessibilityLabel(L("ui-more"))
            .accessibilityIdentifier("forwards-more")
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
    }
}
