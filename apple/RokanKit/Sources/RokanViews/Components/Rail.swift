// The strip of icons a sidebar collapses to. It keeps its size at every interface scale and density. The up and down arrows
// move through all of its groups.
import RokanCore
import RokanKit
import SwiftUI

enum Rail {
    static let cell = CGSize(width: 36, height: 32)
    static let line: CGFloat = 28
    static let edge: CGFloat = 8
    static let gap: CGFloat = 4
    static let status: CGFloat = 5
    static let mark: CGFloat = 6
}

struct RailItem {
    let identifier: String
    let title: String
    let icon: Icon
    var image: NSImage?
    var animated = false
    var detail: String?
    var mark: ThemeColorName?
    var busy = false
    var selected = false
    let action: @MainActor () -> Void
}

struct RailLine: View {
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        settings.theme.color(.separator).frame(width: Rail.line, height: 1).padding(.vertical, Rail.gap)
    }
}

struct RailGroups: View {
    let groups: [[RailItem]]
    @FocusState private var focused: String?
    @State private var hovered: String?
    @ControlMotion private var motion
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        VStack(spacing: 0) {
            ForEach(groups.indices, id: \.self) { index in
                if index > 0 { RailLine() }
                VStack(spacing: 2) {
                    ForEach(groups[index], id: \.identifier) { button($0) }
                }
            }
        }
        .slidingSelection(groups.joined().first(where: \.selected)?.identifier)
        .onMoveCommand { direction in
            if let focused, let next = groups.joined().map(\.identifier).neighbour(of: focused, moving: direction, vertical: true) {
                self.focused = next
            }
        }
    }

    private func button(_ item: RailItem) -> some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radius)
        let tint: ThemeColorName = item.selected ? .textEmphasis : .textSecondary
        let label = [item.title, item.detail].compactMap(\.self).joined(separator: " · ")
        return Button(action: item.action) {
            Group {
                if item.busy { Spinner() }
                else {
                    Image(nsImage: item.image ?? NSImage.icon(item.icon)).renderingMode(.template).glyph(16)
                        .foregroundStyle(theme.color(tint))
                        .hoverAct(item.animated ? item.icon : nil, size: 16, color: tint, hovering: hovered == item.identifier, motion: motion)
                }
            }
            .frame(width: Rail.cell.width, height: Rail.cell.height)
            .overlay(alignment: .topTrailing) {
                if let mark = item.mark {
                    Circle().fill(theme.color(mark)).frame(width: Rail.mark, height: Rail.mark).padding(Rail.mark)
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .animation(motion.hover, value: item.selected)
        .background {
            if item.selected {
                RoundedRectangle(cornerRadius: radius).fill(theme.color(.selectionNav)).raised(.selected, radius: radius).selectionShape()
            }
        }
        .onHover { inside in
            if inside { hovered = item.identifier }
            else if hovered == item.identifier { hovered = nil }
        }
        .focusable()
        .focused($focused, equals: item.identifier)
        .onKeyPress(.return) {
            item.action()
            return .handled
        }
        .accessibilityLabel(label)
        .accessibilityIdentifier(item.identifier)
        .accessibilityAddTraits(item.selected ? .isSelected : [])
        .rokanTooltip(label)
    }
}
