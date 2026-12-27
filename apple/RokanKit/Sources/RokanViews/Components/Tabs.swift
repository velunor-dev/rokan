// Navigation, panel and session tabs. Choice details carry counts. A missing connection state denotes a local session.
// Each fitted strip owns its namespace, including overflow. Keep the spring on the selection shape
// and the shorter color transition on the label. Standalone and multi-select choices have no track.
// PanelTabs moves what does not fit into a menu. The first tab always stays and a selected tab outside the ones that
// fit takes the last place. A move can swap the fitted row, so the focus follows only once the selection arrives.
import RokanCore
import RokanKit
import SwiftUI

extension EnvironmentValues {
    @Entry fileprivate var selectionTrack: Namespace.ID?
    @Entry var selectionLabelAnimation: Animation?
}

private struct SelectionTrack<Value: Equatable>: ViewModifier {
    let selected: Value
    @Namespace private var track
    @ControlMotion private var motion

    func body(content: Content) -> some View {
        content
            .environment(\.selectionTrack, track)
            .environment(\.selectionLabelAnimation, motion.hover)
            .trackingTransition(selected)
            .animation(motion.slide, value: selected)
    }
}

private struct SelectionShape: ViewModifier {
    @Environment(\.selectionTrack) private var track

    func body(content: Content) -> some View {
        if let track {
            content.matchedGeometryEffect(id: "selection", in: track)
                .transition(.identity)
                .allowsHitTesting(false)
        } else {
            content
        }
    }
}

extension View {
    func slidingSelection(_ selected: some Equatable) -> some View {
        modifier(SelectionTrack(selected: selected))
    }

    func selectionShape() -> some View {
        modifier(SelectionShape())
    }
}

struct PanelTab: View {
    let title: String
    var icon: Icon?
    var titled = true
    var count: String?
    var mark: TabMark?
    var spoken: String?
    let selected: Bool
    var help: String?
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @Environment(\.selectionLabelAnimation) private var labelAnimation

    var body: some View {
        let theme = settings.theme
        Button(action: action) {
            HStack(spacing: theme.spacing(0)) {
                if let mark {
                    Group {
                        switch mark {
                        case .busy: Spinner()
                        case .alert: StatusDot(state: .alert)
                        }
                    }.padding(.trailing, CGFloat(theme.metrics.accentLine)).accessibilityHidden(true)
                }
                if let icon {
                    Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                }
                if titled {
                    Text(title).font(Font(theme.font(.body, weight: selected ? .semibold : .regular)))
                }
                if let count {
                    Text(count).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
            }
            .lineLimit(1)
            .foregroundStyle(theme.color(selected || hovering ? .textEmphasis : .textSecondary))
            .frame(height: CGFloat(theme.metrics.h32))
            .contentShape(Rectangle())
            .animation(labelAnimation, value: selected)
            .overlay(alignment: .bottom) {
                if selected {
                    Capsule().fill(theme.color(.statusInfo)).frame(height: CGFloat(theme.metrics.accentLine))
                        .selectionShape()
                }
            }
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(title)
        .rokanTooltip(help ?? title, when: help == nil ? .truncated : .always)
        .accessibilityValue(spoken ?? count ?? "")
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

private extension Choice {
    @MainActor func panelTab(selected: Value, pick: @escaping @MainActor (Value) -> Void) -> some View {
        PanelTab(title: title, count: detail, mark: mark, spoken: spoken, selected: selected == value, help: help) { pick(value) }
            .disabled(!enabled)
            .accessibilityIdentifier(identifier)
    }
}

struct NavTabs<Value: Hashable>: View {
    var panel = false
    let choices: [Choice<Value>]
    let selected: Value
    let pick: @MainActor (Value) -> Void
    @Environment(SettingsStore.self) private var settings

    @FocusState private var focus: Value?

    var body: some View {
        HStack(spacing: settings.theme.spacing(panel ? 3 : 0)) {
            ForEach(choices, id: \.value) { choice in
                Group {
                    if panel {
                        choice.panelTab(selected: selected, pick: pick)
                    } else {
                        TabChoice(choice: choice, selected: selected == choice.value, segment: nil) { pick(choice.value) }
                    }
                }
                .focused($focus, equals: choice.value)
            }
        }
        .onMoveCommand { direction in
            if let value = choices.filter(\.enabled).map(\.value).neighbour(of: selected, moving: direction) {
                pick(value)
                focus = value
            }
        }
    }
}

struct PanelTabs<Value: Hashable>: View {
    let choices: [Choice<Value>]
    let selected: Value
    let moreLabel: String
    var selectionFocus: FocusState<Value?>.Binding?
    let pick: @MainActor (Value) -> Void

    @Environment(SettingsStore.self) private var settings
    @State private var moved: Value?
    @FocusState private var focus: Value?

    static func visible(_ count: Int, of choices: [Choice<Value>], selected: Value) -> [Choice<Value>] {
        let shown = Array(choices.prefix(count))
        guard let hidden = choices.dropFirst(count).first(where: { $0.value == selected }) else { return shown }
        return shown.dropLast() + [hidden]
    }

    var body: some View {
        let fewest = min(choices.first?.value == selected ? 1 : 2, choices.count)
        ViewThatFits(in: .horizontal) {
            ForEach((fewest...choices.count).reversed(), id: \.self) { row($0).fixedSize() }
            row(fewest)
        }
        .onMoveCommand { direction in
            if let value = choices.filter(\.enabled).map(\.value).neighbour(of: selected, moving: direction) { move(to: value) }
        }
        .onChange(of: selected) {
            if moved == selected { (selectionFocus ?? $focus).wrappedValue = selected }
            moved = nil
        }
    }

    private func move(to value: Value) {
        moved = value
        pick(value)
    }

    private func row(_ count: Int) -> some View {
        let shown = Self.visible(count, of: choices, selected: selected)
        let hidden = choices.filter { choice in !shown.contains { $0.value == choice.value } }
        return HStack(spacing: settings.theme.spacing(3)) {
            ForEach(shown, id: \.value) { choice in
                choice.panelTab(selected: selected, pick: pick).focused(selectionFocus ?? $focus, equals: choice.value)
            }
            if !hidden.isEmpty { more(hidden) }
        }
    }

    private func more(_ hidden: [Choice<Value>]) -> some View {
        let theme = settings.theme
        let marked = hidden.filter { $0.mark != nil }
        return RokanMenu(title: moreLabel) {
            for choice in hidden {
                let hint = choice.spoken.map { choice.title + "\n" + $0 } ?? choice.title
                if let icon = choice.leadingIcon {
                    MenuEntry(title: choice.title, icon: icon, image: choice.leadingImage, enabled: choice.enabled, identifier: choice.identifier, hint: hint) { move(to: choice.value) }
                } else {
                    MenuEntry.choice(title: choice.title, checked: false, enabled: choice.enabled, identifier: choice.identifier, hint: hint) {
                        move(to: choice.value)
                    }
                }
            }
        } label: {
            Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon))
                .foregroundStyle(theme.color(.textSecondary))
                .frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h32))
                .overlay(alignment: .topTrailing) {
                    if !marked.isEmpty {
                        Circle().fill(theme.color(marked.contains { $0.mark == .alert } ? .statusAlert : .statusInfo))
                            .frame(width: CGFloat(theme.metrics.radius), height: CGFloat(theme.metrics.radius))
                            .padding(.top, theme.spacing(1))
                    }
                }
        }
        .accessibilityLabel(moreLabel)
        .accessibilityValue(marked.map(\.title).joined(separator: ", "))
        .accessibilityIdentifier("panel-tab-more")
        .rokanTooltip(moreLabel)
    }
}

struct TabChoice<Value: Hashable>: View {
    let choice: Choice<Value>
    let selected: Bool
    var segment: ControlSize?
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    #if canImport(RokanMock)
    @Environment(\.hoveredChoice) private var hoveredChoice
    #endif
    @State private var hovering = false
    @Environment(\.selectionLabelAnimation) private var labelAnimation
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let radius = CGFloat(segment == nil ? metrics.radius : metrics.radiusMark)
        let shape = RoundedRectangle(cornerRadius: radius)
        let height = segment.map { $0.height(metrics) - 2 * CGFloat(metrics.accentLine) } ?? CGFloat(metrics.h32)
        #if canImport(RokanMock)
        let hot = hoveredChoice.map { $0 == choice.identifier } ?? hovering
        #else
        let hot = hovering
        #endif
        Button(action: action) {
            HStack(spacing: theme.spacing(segment == nil ? 1 : 0)) {
                if let icon = choice.icon {
                    Image(icon: icon).glyph(CGFloat(metrics.iconSmall)).frame(width: CGFloat(metrics.h32)).accessibilityHidden(true)
                        .rokanTooltip(choice.title)
                } else {
                    Text(choice.title)
                        .font(Font(theme.font(segment == .compact ? .small : .body)))
                }
                if segment != nil, let count = choice.detail {
                    Text(count)
                        .font(Font(theme.font(.small))).numeric()
                        .foregroundStyle(theme.color(selected ? .textSelected : .textTertiary))
                }
            }
            .lineLimit(1)
            .foregroundStyle(theme.color(selected ? .textEmphasis : .textSecondary))
            .padding(.horizontal, choice.icon == nil ? theme.spacing(segment == .compact ? 1 : 2) : 0)
            .frame(height: height)
            .animation(labelAnimation, value: selected)
            .background {
                if selected {
                    shape.fill(theme.color(segment == nil ? .selectionNav : .selectionSegment))
                        .raised(.selected, radius: radius)
                        .selectionShape()
                } else if hot && choice.enabled {
                    if segment == nil {
                        shape.strokeBorder(theme.color(.separator), lineWidth: CGFloat(metrics.separator))
                    } else {
                        shape.fill(theme.color(.hoverRow))
                    }
                }
            }
            .overlay(alignment: .topTrailing) {
                if segment == nil, let count = choice.detail {
                    NavBadge(count: count, selected: selected)
                }
            }
            .contentShape(shape)
        }
        .buttonStyle(PressStyle())
        .disabled(!choice.enabled)
        .onHover { hovering = $0 }
        .animation(motion.hover, value: hovering)
        .accessibilityLabel(choice.title)
        .rokanTooltip(choice.help ?? "")
        .accessibilityValue(choice.spoken ?? choice.detail ?? "")
        .accessibilityIdentifier(choice.identifier)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct NavBadge: View {
    let count: String
    let selected: Bool
    @Environment(SettingsStore.self) private var settings
    @Environment(\.selectionLabelAnimation) private var labelAnimation

    var body: some View {
        let theme = settings.theme
        let scale = CGFloat(theme.metrics.scale)
        Text(verbatim: count)
            .font(Font(Theme.uiFont(family: theme.uiFamily, size: 10 * scale, weight: .semibold))).numeric()
            .foregroundStyle(theme.color(selected ? .background : .text))
            .lineLimit(1)
            .minimumScaleFactor(0.6)
            .padding(.horizontal, 2 * scale)
            .frame(minWidth: 14 * scale, maxWidth: 26 * scale, minHeight: 14 * scale, maxHeight: 14 * scale)
            .fixedSize()
            .background(theme.color(selected ? .statusInfo : .hoverButton), in: Capsule())
            .animation(labelAnimation, value: selected)
            .alignmentGuide(.trailing) { _ in 11 * scale }
            .offset(y: -2 * scale)
            .allowsHitTesting(false)
            .accessibilityHidden(true)
    }
}

struct SessionTabBar<Trailing: View>: View {
    struct Item: Identifiable {
        let id: String
        let title: String
        var state: DotState?
        var unread = 0
    }

    let tabs: [Item]
    let selected: String
    let select: (String) -> Void
    let close: (String) -> Void
    let add: @MainActor () -> Void
    @ViewBuilder let trailing: () -> Trailing
    @Environment(SettingsStore.self) private var settings
    @State private var hovered: String?
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let strip = HStack(spacing: theme.spacing(0)) {
            ForEach(tabs) { tab in
                item(tab, theme).id(tab.id)
            }
        }
        HStack(spacing: theme.spacing(0)) {
            ViewThatFits(in: .horizontal) {
                strip.fixedSize()
                ScrollViewReader { proxy in
                    ScrollView(.horizontal, showsIndicators: false) { strip }
                        .fixedSize(horizontal: false, vertical: true)
                        .onChange(of: selected, initial: true) { _, id in proxy.scrollTo(id) }
                }
            }
            .frame(height: CGFloat(metrics.h32), alignment: .bottom)
            IconButton(symbol: .plus, label: L("ui-action-new-local-terminal"), size: .inline, action: add)
            Spacer(minLength: 0)
            trailing()
        }
        .padding(.horizontal, theme.spacing(1))
        .frame(height: CGFloat(metrics.h32))
        .background(alignment: .bottom) { theme.color(.separator).frame(height: CGFloat(metrics.separator)) }
        .background(theme.color(.panel))
    }

    private func item(_ tab: Item, _ theme: Theme) -> some View {
        let active = selected == tab.id
        return HStack(spacing: theme.spacing(1)) {
            Button { select(tab.id) } label: {
                HStack(spacing: theme.spacing(1)) {
                    if let state = tab.state {
                        StatusDot(state: state)
                    } else {
                        Image(icon: .terminalWindow).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                    }
                    Text(tab.title).lineLimit(1).truncationMode(.middle)
                    if tab.unread > 0 { CountBadge(count: tab.unread) }
                }
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(active ? .textEmphasis : .textSecondary))
                .padding(.leading, theme.spacing(2))
                .frame(height: CGFloat(theme.metrics.h28))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(active ? .isSelected : [])
            .rokanTooltip(tab.title, when: .truncated)
            if active {
                IconButton(symbol: .x, label: L("ui-action-close-tab"), size: .inline) { close(tab.id) }
            }
        }
        .padding(.trailing, theme.spacing(active ? 0 : 1))
        .background(SessionTabBackground(active: active, hovering: hovered == tab.id))
        .onHover { hovered = $0 ? tab.id : nil }
        .animation(motion.hover, value: hovered)
    }
}

struct SessionTabBackground: View {
    let active: Bool
    let hovering: Bool
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radius)
        let shape = UnevenRoundedRectangle(topLeadingRadius: radius, topTrailingRadius: radius)
        if active {
            shape.fill(theme.color(.terminal))
                .overlay(shape.strokeBorder(theme.color(.separator), lineWidth: CGFloat(theme.metrics.separator)))
                .overlay(alignment: .bottom) { theme.color(.terminal).frame(height: CGFloat(theme.metrics.separator)) }
        } else if hovering {
            shape.fill(theme.color(.hoverRow))
        }
    }
}
