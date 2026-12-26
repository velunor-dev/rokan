// Welcome scale previews. Metrics already include the active scale, so apply the ratio of preview to current
// scale. Keep the current choice available even when it falls outside the presets.
import RokanCore
import RokanKit
import SwiftUI

struct ScaleCards: View {
    let status: PickStatus
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var width: CGFloat = 0

    static func scales(for current: UInt32) -> [UInt32] {
        Set([90, 100, 110, current]).sorted()
    }

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        let current = settings.snapshot.uiScale
        let scales = Self.scales(for: current)
        let gap = theme.spacing(2)
        let room = max(width - gap * CGFloat(scales.count - 1), 0)
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: gap) {
                ForEach(scales, id: \.self) { scale in
                    ScaleCard(scale: scale, current: current, line: line) { pick(scale) }
                        .frame(width: room / CGFloat(scales.count))
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
            .fixedSize(horizontal: false, vertical: true)
            .focusable(interactions: .activate)
            .onMoveCommand { direction in
                if let scale = scales.neighbour(of: current, moving: direction) { pick(scale) }
            }
            if let error = status.error {
                ErrorText(text: error)
            }
        }
    }

    private func pick(_ scale: UInt32) {
        status.run { try await settings.setUiScale(scale) }
    }
}

private struct ScaleCard: View {
    let scale: UInt32
    let current: UInt32
    let line: CGFloat
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let ratio = CGFloat(scale) / CGFloat(current)
        let percent = RokanCore.percent(permille: UInt16(clamping: scale * 10))
        let caption = scale == 100 ? L("ui-welcome-scale-default", ["percent": percent]) : percent
        let selected = scale == current
        let shape = RoundedRectangle(cornerRadius: CGFloat(metrics.radius))
        Button(action: action) {
            VStack(alignment: .leading, spacing: theme.spacing(1) + theme.spacing(0)) {
                Text(caption)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
                HStack(spacing: theme.spacing(1)) {
                    Circle()
                        .fill(theme.color(.statusOk))
                        .frame(width: (theme.spacing(1) + theme.spacing(0)) * ratio, height: (theme.spacing(1) + theme.spacing(0)) * ratio)
                    Text(L("ui-sample-host"))
                        .font(.system(size: CGFloat(metrics.body) * ratio, weight: .bold))
                        .foregroundStyle(theme.color(.textEmphasis))
                    Text(verbatim: RokanCore.percent(permille: 230))
                        .font(.system(size: CGFloat(metrics.caption) * ratio, design: .monospaced))
                        .foregroundStyle(theme.color(.textSecondary))
                }
                .lineLimit(1)
                .minimumScaleFactor(0.65)
                .frame(height: CGFloat(metrics.h32) * ratio)
            }
            .frame(height: CGFloat(metrics.scaleCardHeight))
            .padding(.horizontal, theme.spacing(2))
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlay(shape.strokeBorder(theme.color(selected ? .textTertiary : .separator), lineWidth: line))
            .contentShape(shape)
        }
        .buttonStyle(NavStyle(theme: theme, selected: false, hovering: hovering))
        .onHover { hovering = $0 }
        .accessibilityIdentifier("scale-\(scale)")
        .accessibilityLabel(caption)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
