// SwiftUI filter rows, section titles and wrapping chips. See SidebarCells for the virtualized host sidebar.
// Reopening the dock inserts SwiftUI focus items after AppKit built the window's key loop. SidebarKeyLoop rebuilds it once
// when the new sidebar has its final row frames.
import RokanKit
import SwiftUI

struct SidebarItem<Leading: View>: View {
    let title: String
    let identifier: String
    var selected = false
    var count: String?
    var help: String?
    @ViewBuilder let leading: () -> Leading
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        Button(action: action) {
            HStack(spacing: theme.spacing(1)) {
                if Leading.self != EmptyView.self {
                    leading().frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
                }
                Text(title)
                    .font(Font(theme.font(.body, weight: selected ? .medium : .regular)))
                    .foregroundStyle(theme.color(selected ? .textEmphasis : .text))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 0)
                if let count {
                    Text(count).numeric().font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                }
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h32))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(interactions: .activate)
        .accessibilityLabel(title)
        .accessibilityValue(count ?? "")
        .accessibilityIdentifier(identifier)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .background {
            let radius = CGFloat(theme.metrics.radiusPanel)
            let shape = RoundedRectangle(cornerRadius: radius)
            if selected {
                shape.fill(theme.color(.selectionNav)).raised(.selected, radius: radius)
            } else {
                shape.fill(hovering ? theme.color(.hoverRow) : .clear)
            }
        }
        .animation(motion.hover, value: hovering)
        .onHover { hovering = $0 }
        .rokanTooltip(help ?? title, when: help == nil ? .truncated : .always)
    }
}

struct SectionTitle<Trailing: View>: View {
    let title: String
    @ViewBuilder var trailing: () -> Trailing
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Text(title)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
            trailing()
        }
        .groupLabel(theme)
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h28))
        .padding(.top, theme.spacing(3))
    }
}

extension SectionTitle where Trailing == EmptyView {
    init(titleID: String) {
        self.init(title: L(titleID))
    }

    init(title: String) {
        self.init(title: title) { EmptyView() }
    }
}

struct Chip: View {
    let title: String
    var count: String?
    var help: String?
    let identifier: String
    let selected: Bool
    let action: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @ControlMotion private var motion
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        Button(action: action) {
            HStack(spacing: theme.spacing(1)) {
                Text(title).foregroundStyle(theme.color(selected ? .textEmphasis : .textSecondary))
                if let count {
                    Text(count).numeric().foregroundStyle(theme.color(.textTertiary))
                }
            }
            .font(Font(theme.font(.small)))
            .lineLimit(1)
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h24))
            .background(Capsule().fill(theme.color(selected ? .selectionSegment : hovering ? .hoverButton : .control)))
            .overlay(Capsule().strokeBorder(theme.color(selected ? .textTertiary : .border)))
            .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .focusable(interactions: .activate)
        .animation(motion.hover, value: hovering)
        .onHover { hovering = $0 }
        .accessibilityIdentifier(identifier)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct Flow: Layout {
    let spacing: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let lines = arrange(width: proposal.width ?? .infinity, subviews)
        return CGSize(width: proposal.width ?? lines.width, height: lines.height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        for (subview, point) in zip(subviews, arrange(width: bounds.width, subviews).points) {
            subview.place(at: CGPoint(x: bounds.minX + point.x, y: bounds.minY + point.y), proposal: .unspecified)
        }
    }

    private func arrange(width: CGFloat, _ subviews: Subviews) -> (points: [CGPoint], width: CGFloat, height: CGFloat) {
        var points: [CGPoint] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var line: CGFloat = 0
        var widest: CGFloat = 0
        for subview in subviews {
            let size = subview.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                x = 0
                y += line + spacing
                line = 0
            }
            points.append(CGPoint(x: x, y: y))
            widest = max(widest, x + size.width)
            x += size.width + spacing
            line = max(line, size.height)
        }
        return (points, widest, y + line)
    }
}

struct SidebarKeyLoop: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { Probe() }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class Probe: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard window != nil else { return }
            DispatchQueue.main.async { [weak self] in
                self?.window?.recalculateKeyViewLoop()
            }
        }
    }
}
