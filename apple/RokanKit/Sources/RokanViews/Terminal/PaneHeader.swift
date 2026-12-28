// Pane header and the marks shared with tabs and sidebar.
import RokanCore
import RokanKit
import SwiftUI

struct PaneHeader: View {
    let session: SessionView
    let tab: RokanCore.TabView
    let focused: Bool
    let store: SessionsStore
    let cache: TerminalViewCache
    @Environment(MonitorStore.self) private var monitor
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let container = session.container
        let connection = MonitorDisplay.connection(of: session.target)
        let status = TerminalToolbar.trailing(latency: connection.flatMap { monitor.latency(session: session.id, connection: $0, in: store) }, grid: cache.grids[session.id])
        let keepHelp = TerminalToolbar.keepHelp(session, agent: monitor.agent(session: session.id, in: store))
        let keeping = connection.map { _ in
            "\(L("ui-keep-session")) · \(L(session.keeping ? "ui-keep-on" : "ui-keep-off"))\n\(keepHelp)"
        }
        let help = [session.address, session.endpoint, session.title, status.latency, keeping, session.encoding, status.size, session.statusText]
            .compactMap { $0 }.joined(separator: "\n")
        PanelHeader {
            if container != nil {
                Image(icon: .cube).glyph(CGFloat(metrics.iconSmall)).accessibilityLabel(L("ui-nav-containers"))
            } else if case .local = session.target, session.statusText == nil {
                Image(icon: .terminalWindow).glyph(CGFloat(metrics.iconSmall)).accessibilityHidden(true)
            } else {
                Dot(style: .session(session.dot))
            }
            Text(container?.name ?? (focused ? session.address : session.title))
                .font(Font(theme.font(.body, weight: focused ? .semibold : .regular)))
                .foregroundStyle(theme.color(focused ? .textEmphasis : .textSecondary))
                .lineLimit(1)
                .layoutPriority(1)
                .accessibilityValue(session.statusText ?? "")
                .rokanTooltip(help)
            if let container {
                Text(container.image)
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    .lineLimit(1).truncationMode(.middle).rokanTooltip(container.image, when: .truncated)
            }
            if let directory = session.cwd {
                Text(directory)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .lineLimit(1)
                    .truncationMode(.head)
                    .accessibilityIdentifier("pane-directory-\(session.id)")
            }
            if let latency = status.latency {
                Text(latency).numeric().foregroundStyle(theme.color(.textTertiary))
                    .fixedSize().accessibilityIdentifier("toolbar-latency")
            }
            if connection != nil, session.status == .connected, !session.keeping {
                Text("· " + L("ui-keep-off-short")).foregroundStyle(theme.color(.textTertiary)).lineLimit(1)
                    .rokanTooltip(keepHelp)
            }
            if let notice = session.notice {
                TimelineView(.everyMinute) { _ in
                    Text(bellAge(at: notice.at))
                        .foregroundStyle(theme.color(.textAlert))
                        .lineLimit(1)
                        .accessibilityIdentifier("pane-status-\(session.id)")
                }
            }
            if session.interrupted {
                Marker(labelID: "ui-session-interrupted", color: .statusWarn)
            }
            if focused, let error = TerminalToolbar.failure(store: store, session: session) {
                ErrorText(text: error, role: .small).rokanTooltip(error, when: .truncated).accessibilityIdentifier("toolbar-error")
            }
            Spacer(minLength: 0)
            TerminalToolbar(store: store, tab: tab, registry: cache.registry, session: session, focused: focused, info: help)
                .layoutPriority(2)
        }
        .font(Font(theme.font(.small)))
        .background(theme.color(focused ? .hoverRow : .panel))
        .overlay(alignment: .leading) {
            if focused {
                theme.color(session.receiving ? .statusWarn : .chartBlue)
                    .frame(width: CGFloat(metrics.accentLine), height: theme.spacing(3))
                    .padding(.leading, theme.spacing(0))
            }
        }
        .contentShape(Rectangle())
        .onTapGesture { store.focus(session: session.id) }
        .rokanTooltip(help)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(tab.leaves.count == 1 ? "toolbar" : "pane-header-\(session.id)")
    }
}

struct PaneGlyph: View {
    let icon: Icon
    let open: Bool
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let metrics = settings.theme.metrics
        Image(icon: icon).glyph(CGFloat(metrics.iconSmall))
            .foregroundStyle(settings.theme.color(open ? .textEmphasis : .textSecondary))
            .frame(width: CGFloat(metrics.h24), height: CGFloat(metrics.h24))
            .contentShape(Rectangle())
    }
}

struct Rule: View {
    let height: CGFloat
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        Rectangle()
            .fill(settings.theme.color(.border))
            .frame(width: CGFloat(settings.theme.metrics.separator) / displayScale, height: height)
            .accessibilityHidden(true)
    }
}

struct Marker: View {
    let labelID: String
    let color: ThemeColorName
    var helpID: String?
    var identifier: String?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let help = helpID.map(L) ?? ""
        Text(L(labelID))
            .font(Font(settings.theme.font(.small)))
            .foregroundStyle(settings.theme.color(color))
            .lineLimit(1)
            .rokanTooltip(help)
            .accessibilityIdentifier(identifier ?? "")
    }
}

enum DotStyle: Hashable {
    case spinner
    case filled(ThemeColorName)
    case hollow(ThemeColorName)
    case symbol(Icon, ThemeColorName)

    static func host(_ status: HostStatus) -> DotStyle {
        switch status {
        case .connected: .filled(.statusOk)
        case .idle: .hollow(.textTertiary)
        case .connecting, .reconnecting, .background(reason: nil, _): .spinner
        case .loginFailed, .failed, .hostKey, .background: .filled(.statusAlert)
        }
    }

    static func session(_ dot: SessionDot) -> DotStyle {
        switch dot {
        case .hidden: .hollow(.textTertiary)
        case .busy: .spinner
        case .alert: .filled(.statusAlert)
        case .ended: .filled(.textTertiary)
        case .succeeded: .symbol(.check, .statusOk)
        case .failed: .symbol(.x, .statusAlert)
        case .finished: .symbol(.check, .textTertiary)
        case .output: .filled(.statusOk)
        case .quiet: .hollow(.statusOk)
        }
    }
}

struct Dot: View {
    let style: DotStyle
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Group {
            switch style {
            case .spinner: Spinner()
            case .filled(let color): Circle().fill(theme.color(color))
            case .hollow(let color): Circle().strokeBorder(theme.color(color))
            case .symbol(let name, let color):
                Image(icon: name).resizable().scaledToFit().foregroundStyle(theme.color(color))
            }
        }
        .frame(width: theme.spacing(2), height: theme.spacing(2))
        .accessibilityHidden(true)
    }
}
