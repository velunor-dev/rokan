// Center monitor text between the cap line and the first baseline. For CJK fallback fonts,
// measure the actual upper ink bound because the UI font's cap height only covers Latin.
import RokanCore
import RokanKit
import SwiftUI

private struct CapCenter: Layout {
    let height: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        subviews[0].sizeThatFits(proposal)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let baseline = subviews[0].dimensions(in: proposal)[VerticalAlignment.firstTextBaseline]
        subviews[0].place(at: CGPoint(x: bounds.minX, y: bounds.midY + height / 2 - baseline), proposal: proposal)
    }
}

extension View {
    func monitorText(_ font: NSFont, _ text: String = "") -> some View {
        let height: CGFloat
        if text.unicodeScalars.contains(where: { (0x3400...0x9fff).contains($0.value) }) {
            let line = CTLineCreateWithAttributedString(NSAttributedString(string: text, attributes: [.font: font]))
            height = CTLineGetBoundsWithOptions(line, .useGlyphPathBounds).maxY
        } else {
            height = font.capHeight
        }
        return CapCenter(height: height) { self.font(Font(font)).numeric() }
    }
}

struct PanelHeader<Content: View>: View {
    var height: CGFloat?
    var monitor = false
    var trailing: CGFloat?
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings
    @Environment(\.popoverRoom) private var popoverRoom
    @Environment(\.rowMove) private var move

    var body: some View {
        // Without its own element a header hands its frame and actions to a lone control in it. A title takes the moves.
        if move == nil { row.accessibilityElement(children: .contain) } else { row }
    }

    private var row: some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(1), content: content)
            .lineLimit(1)
            .padding(.leading, theme.spacing(2))
            // In a popover the controls line up with the buttons of the rows.
            .padding(.trailing, trailing ?? theme.spacing(popoverRoom.isFinite ? 1 : 0))
            .frame(height: monitor ? theme.spacing(6) : height ?? CGFloat(theme.metrics.h32))
            .overlay(alignment: .bottom) {
                if !monitor { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            }
    }
}

struct PanelShell<Trailing: View, Content: View>: View {
    let title: String
    var titleHelp: String?
    var meta: String?
    var metaColor: ThemeColorName?
    var supplement: String?
    var mark: String?
    var monitor = false
    var chartBottom = false
    var inlineTrailing = false
    var embedded = false
    var expanded: Binding<Bool>?
    var expansionRows: Int?
    @Environment(\.lastOpenDetail) private var lastOpenDetail
    @ViewBuilder let trailing: () -> Trailing
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let embedded = embedded || monitor
        let shape = RoundedRectangle(cornerRadius: embedded ? 0 : CGFloat(theme.metrics.radiusPanel))
        let line = CGFloat(theme.metrics.separator)
        VStack(spacing: 0) {
            PanelHeader(monitor: monitor) {
                if let expanded {
                    Button { expanded.wrappedValue.toggle() } label: {
                        HStack(spacing: theme.spacing(1)) {
                            DisclosureCaret(open: expanded.wrappedValue, size: CGFloat(theme.metrics.count))
                            heading
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint(L(expanded.wrappedValue ? "ui-group-collapse" : "ui-group-expand"))
                } else {
                    heading
                }
                trailing()
            }
            .modifier(MovableHeading())
            if let expanded {
                Expansion(open: expanded.wrappedValue, rows: expansionRows) { bodyContent }
            } else {
                bodyContent
            }
        }
        .overlay(alignment: .bottom) {
            if monitor { theme.color(.separator).frame(height: line) }
        }
        .frame(maxHeight: monitor && lastOpenDetail ? .infinity : nil, alignment: .top)
        .background(theme.color(.panel))
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: embedded ? 0 : line / 2))
        .background(shape.stroke(theme.color(.terminal).opacity(0.45), lineWidth: embedded ? 0 : line))
    }

    @ViewBuilder private var bodyContent: some View {
        content().environment(\.lineInset, monitor ? settings.theme.spacing(2) : 0)
        if monitor && !chartBottom { Color.clear.frame(height: CGFloat(settings.theme.metrics.scale)) }
    }

    @ViewBuilder private var heading: some View {
        let theme = settings.theme
        let font = embedded ? theme.font(.small) : theme.font(.body, weight: .semibold)
        Group {
            if monitor { Text(title).monitorText(font, title) }
            else { Text(title).font(Font(font)) }
        }
        .foregroundStyle(theme.color(embedded ? .textSecondary : .textEmphasis))
        .accessibilityAddTraits(.isHeader)
        .rokanTooltip(titleHelp ?? "")
        if let mark { Mark(text: mark) }
        if let meta {
            Group {
                if monitor { Text(meta).monitorText(theme.font(.small), meta) }
                else { Text(meta).font(Font(theme.font(.small))).numeric() }
            }
            .foregroundStyle(theme.color(metaColor ?? (monitor ? .textSecondary : .textTertiary)))
        }
        if let supplement {
            Text(verbatim: "· " + supplement)
                .monitorText(theme.font(.small), supplement)
                .foregroundStyle(theme.color(.textTertiary))
                .rokanTooltip(supplement, when: .truncated)
        }
        if !inlineTrailing { Spacer(minLength: 0) }
    }
}

struct ListRow: View {
    @Environment(\.truncationMode) private var truncationMode
    var time: String?
    var state: DotState?
    var busy = false
    var symbol: Icon?
    var image: NSImage?
    var symbolColor = ThemeColorName.textTertiary
    var animateIcon = false
    let text: String
    var color = ThemeColorName.text
    var meta: String?
    var help: String?
    var visibility: TooltipVisibility = .truncated
    var compactMeta = false
    var alertMeta = false
    var mono = false
    var trailingInset: CGFloat = 0
    @Environment(SettingsStore.self) private var settings
    #if canImport(RokanMock)
    @Environment(\.forcedState) private var forcedState
    #endif
    @State private var hovering = false
    @ControlMotion private var motion

    var body: some View {
        let theme = settings.theme
        #if canImport(RokanMock)
        let hot = forcedState.map { $0 == .hover } ?? hovering
        #else
        let hot = hovering
        #endif
        HStack(spacing: theme.spacing(1)) {
            if let time {
                Text(time)
                    .numeric()
                    .frame(width: theme.spacing(6) + theme.spacing(1), alignment: .leading)
            }
            if busy { Spinner() } else if let state { StatusDot(state: state) }
            if let symbol {
                let size = CGFloat(theme.metrics.iconSmall)
                Image(nsImage: image ?? .icon(symbol)).renderingMode(.template).glyph(size)
                    .hoverAct(animateIcon ? symbol : nil, size: size, color: .textTertiary, hovering: hovering, motion: motion)
                    .foregroundStyle(theme.color(symbolColor))
                    .accessibilityHidden(true)
            }
            Text(text)
                .truncationMode(symbol == nil ? truncationMode : .middle)
                .font(Font(theme.font(mono ? .mono : .body)))
                .foregroundStyle(theme.color(color))
                .frame(maxWidth: .infinity, alignment: .leading)
            if let meta {
                Text(meta).numeric().foregroundStyle(theme.color(alertMeta ? .textAlert : .textTertiary))
                    .frame(maxWidth: CGFloat(theme.metrics.dockMin), alignment: .trailing)
                    .fixedSize(horizontal: compactMeta, vertical: false)
            }
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(.textTertiary))
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(2))
        .padding(.trailing, trailingInset)
        .frame(height: CGFloat(theme.metrics.h28))
        .background(hot ? theme.color(.hoverRow) : .clear)
        .contentShape(Rectangle())
        .rokanTooltip(help ?? [text, meta].compactMap { $0 }.joined(separator: "\n"), when: visibility)
        .onHover { hovering = $0 }
        .animation(motion.hover, value: hovering)
        .accessibilityElement(children: .combine)
    }
}

struct BannerButton {
    let title: String
    var danger = false
    var enabled = true
    var help: String?
    var identifier = ""
    let action: @MainActor () -> Void
}

struct PanelBanner: View {
    let title: String
    var detail: String?
    var symbol: Icon?
    var alert = false
    var warning = false
    var progress = false
    var buttons: [BannerButton] = []
    var dismiss: (@MainActor () -> Void)?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let tone: ThemeColorName? = alert ? .textAlert : warning ? .statusWarn : nil
        HStack(spacing: theme.spacing(1)) {
            if progress { Spinner().accessibilityHidden(true) }
            if let symbol { Image(icon: symbol).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(tone ?? .icon)).accessibilityHidden(true) }
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(verbatim: title).foregroundStyle(theme.color(tone ?? .text))
                if let detail {
                    Text(verbatim: detail).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
            }.fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading)
            ForEach(buttons.indices, id: \.self) { i in
                let button = buttons[i]
                Button(button.title, action: button.action)
                    .buttonStyle(RokanButtonStyle(kind: button.danger ? .danger : .secondary, size: .compact))
                    .disabled(!button.enabled)
                    .accessibilityIdentifier(button.identifier)
                    .rokanTooltip(button.help ?? "")
            }
            if let dismiss { IconButton(symbol: .x, label: L("ui-close"), size: .inline, action: dismiss) }
        }
        .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(1))
        .frame(minHeight: CGFloat(theme.metrics.h32)).background(theme.color(.panel))
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
    }
}

struct PanelTableRow<Content: View>: View {
    var header = false
    var dense = false
    var selected = false
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings
    @State private var hovered = false

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1), content: content)
            .font(Font(theme.font(header ? .small : .body))).numeric().foregroundStyle(theme.color(header ? .textTertiary : .text))
            .lineLimit(1).padding(.horizontal, theme.spacing(2))
            .frame(maxWidth: .infinity, minHeight: CGFloat(header || dense ? theme.metrics.h28 : theme.metrics.h32), alignment: .leading)
            .background(selected ? theme.color(.selectionRow) : hovered && !header ? theme.color(.hoverRow) : .clear)
            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            .contentShape(Rectangle()).onHover { hovered = $0 }
    }
}

struct PanelOutput: View {
    let text: String
    var maxHeight = CGFloat.infinity
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        ScrollViewReader { proxy in
            ScrollView {
                Text(verbatim: text).font(Font(theme.font(.small)).monospaced()).textSelection(.enabled)
                    .foregroundStyle(theme.color(.textSecondary)).frame(maxWidth: .infinity, alignment: .leading)
                    .fixedSize(horizontal: false, vertical: true).padding(theme.spacing(1)).id("output")
            }
            .frame(maxHeight: min(maxHeight, CGFloat(theme.metrics.h48 * 4))).fixedSize(horizontal: false, vertical: true)
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            .onChange(of: text, initial: true) { _, _ in proxy.scrollTo("output", anchor: .bottom) }
        }
    }
}
