import RokanCore
import RokanKit
import SwiftUI

enum DotState {
    case ok, warn, alert, offline

    init(_ dot: ManageDot) {
        self = switch dot {
        case .ok: .ok
        case .warn: .warn
        case .alert: .alert
        case .offline: .offline
        }
    }

    var color: ThemeColorName {
        switch self {
        case .ok: .statusOk
        case .warn: .statusWarn
        case .alert: .statusAlert
        case .offline: .textDisabled
        }
    }

    @MainActor var label: String {
        switch self {
        case .ok: L("ui-state-ok")
        case .warn: L("ui-state-warn")
        case .alert: L("ui-monitor-alert")
        case .offline: L("ui-host-status-idle")
        }
    }
}

struct StatusDot: View {
    let state: DotState
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let color = theme.color(state.color)
        Group {
            if state == .offline {
                Circle().strokeBorder(color, lineWidth: CGFloat(theme.metrics.accentLine) * 0.75)
            } else {
                Circle().fill(color)
            }
        }
        .frame(width: theme.spacing(1), height: theme.spacing(1))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(state.label)
    }
}

struct CountBadge: View {
    let count: Int
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let side = theme.spacing(3)
        Text(verbatim: String(count)).numeric()
            .font(Font(Theme.uiFont(family: theme.uiFamily, size: CGFloat(theme.metrics.count), weight: .semibold)))
            .foregroundStyle(theme.color(.textEmphasis))
            .lineLimit(1)
            .padding(.horizontal, theme.spacing(0))
            .frame(minWidth: side, minHeight: side)
            .background(theme.color(.selectionSegment), in: Capsule())
            .fixedSize()
    }
}

struct Tag: View {
    let text: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Text(text)
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textSecondary))
            .lineLimit(1)
            .padding(.horizontal, theme.spacing(1))
            .frame(height: CGFloat(theme.metrics.h24))
            .overlay(Capsule().strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator)))
            .contentShape(Capsule())
    }
}

struct Mark: View {
    let text: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Text(text)
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textSecondary))
            .lineLimit(1)
            .padding(.horizontal, CGFloat(theme.metrics.radius))
            .frame(height: CGFloat(theme.metrics.h20))
            .background(Color(nsColor: theme.nsColor(.hairline).withAlphaComponent(0.06)), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusMark)))
    }
}

extension View {
    func numeric() -> some View { monospacedDigit() }

    func groupLabel(_ theme: Theme) -> some View {
        font(Font(theme.font(.groupLabel)))
            .tracking(CGFloat(theme.metrics.groupTracking))
            .foregroundStyle(theme.color(.textTertiary))
            .offset(y: CGFloat(theme.metrics.groupOffset))
    }
}

extension Theme {
    func groupLabel(_ title: String, style: NSParagraphStyle) -> NSAttributedString {
        NSAttributedString(string: title, attributes: [
            .font: font(.groupLabel), .foregroundColor: nsColor(.textTertiary),
            .kern: CGFloat(metrics.groupTracking), .paragraphStyle: style,
        ])
    }
}
