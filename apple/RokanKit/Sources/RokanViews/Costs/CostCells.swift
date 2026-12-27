// Cells of the cost table. The name speaks for its row: what it is, when it is due and what it costs. An action the core
// asks for stays in sight; the others appear with the pointer or the selection. A label draws its text inside its
// alignment rectangle, so a frame of its intrinsic width would cut it.
import AppKit
import RokanCore
import RokanKit

final class CostNameCell: TextCell {
    static let reuse = NSUserInterfaceItemIdentifier("cost-name")
    private let kind = NSImageView()
    private let hosts = NSTextField(labelWithString: "")
    private let mark = NSImageView()
    private var gap: CGFloat = 0
    private var size: CGFloat = 0

    override init(identifier: NSUserInterfaceItemIdentifier) {
        super.init(identifier: identifier)
        hosts.setAccessibilityElement(false)
        kind.setAccessibilityElement(false)
        mark.setAccessibilityElement(false)
        for view in [kind, hosts, mark] { addSubview(view) }
    }

    required init?(coder: NSCoder) { nil }

    func show(_ cost: CostRow, theme: Theme) {
        show(cost.name, font: theme.font(.body), color: theme.nsColor(.text), theme: theme, identifier: "cost-\(cost.id)")
        label.spoken = [cost.name, cost.hosts, cost.due.text, cost.left.text, cost.price.text, cost.mark].compactMap(\.self).joined(separator: ", ")
        gap = theme.spacing(1)
        size = CGFloat(theme.metrics.iconSmall)
        kind.image = .icon(cost.kind.icon, size: size)
        kind.contentTintColor = theme.nsColor(.icon)
        hosts.stringValue = cost.hosts ?? ""
        hosts.font = theme.font(.small)
        hosts.textColor = theme.nsColor(.textTertiary)
        hosts.isHidden = cost.hosts == nil
        mark.image = .icon(.warning, size: size)
        mark.contentTintColor = theme.nsColor(.statusWarn)
        mark.isHidden = cost.mark == nil
        mark.setRokanTooltip(cost.mark, theme: theme)
        needsLayout = true
    }

    private static func whole(_ label: NSTextField) -> NSSize {
        label.frame(forAlignmentRect: NSRect(origin: .zero, size: label.intrinsicContentSize)).size
    }

    override func layout() {
        super.layout()
        let start = label.frame.minX
        kind.frame = NSRect(x: start, y: (bounds.height - size) / 2, width: size, height: size)
        let x = start + size + gap
        let count = hosts.isHidden ? .zero : Self.whole(hosts)
        let after = (hosts.isHidden ? 0 : count.width + gap) + (mark.isHidden ? 0 : size + gap)
        label.frame.origin.x = x
        label.frame.size.width = max(0, min(Self.whole(label).width, bounds.width - gap - x - after))
        hosts.frame = NSRect(x: label.frame.maxX + gap, y: (bounds.height - count.height) / 2, width: count.width, height: count.height)
        mark.frame = NSRect(x: (hosts.isHidden ? label : hosts).frame.maxX + gap, y: (bounds.height - size) / 2, width: size, height: size)
    }
}

final class CostRowView: HostRowView {
    static let cost = NSUserInterfaceItemIdentifier("cost-row")
    private(set) var hovering = false { didSet { reveal() } }
    override var isSelected: Bool { didSet { reveal() } }

    override init(frame: NSRect) {
        super.init(frame: frame)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.inVisibleRect, .activeInKeyWindow, .mouseEnteredAndExited], owner: self))
    }

    required init?(coder: NSCoder) { nil }

    private func reveal() {
        for case let cell as CostActionsCell in subviews { cell.reveal() }
        needsDisplay = true
    }

    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }

    override func prepareForReuse() {
        super.prepareForReuse()
        hovering = false
    }

    override func drawBackground(in dirtyRect: NSRect) {
        super.drawBackground(in: dirtyRect)
        guard hovering, !isSelected, !isGroupRowStyle, let theme else { return }
        theme.nsColor(.hoverRow).setFill()
        dirtyRect.fill()
    }
}

final class CostActionsCell: NSTableCellView {
    enum Button: Equatable {
        case action(CostAction), edit, more
    }

    static let reuse = NSUserInterfaceItemIdentifier("cost-actions")
    private let first = RowActionButton()
    private let more = RowActionButton()
    private var action: CostAction?
    private var inset: CGFloat = 0
    private var size: CGFloat = 0
    var onAction: (@MainActor (Button, NSView) -> Void)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        for button in [first, more] {
            button.isBordered = false
            button.target = self
            button.action = #selector(clicked(_:))
            addSubview(button)
        }
    }

    required init?(coder: NSCoder) { nil }

    func show(_ cost: CostRow, theme: Theme) {
        action = cost.action
        switch cost.action {
        case .renew: first.show(title: L("ui-costs-renewed"), theme: theme)
        case .lookUp: first.show(icon: .arrowClockwise, label: L("ui-costs-look-up"), theme: theme)
        case nil: first.show(icon: .pencilSimple, label: L("ui-host-action-edit"), theme: theme)
        }
        first.setAccessibilityIdentifier("cost-\(cost.action?.name ?? "edit")-\(cost.id)")
        more.show(icon: .dotsThree, label: L("ui-costs-more"), theme: theme)
        more.setAccessibilityIdentifier("cost-more-\(cost.id)")
        inset = theme.spacing(1)
        size = CGFloat(theme.metrics.h24)
        reveal()
        needsLayout = true
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        reveal()
    }

    func reveal() {
        let row = superview as? CostRowView
        let visible = action != nil || row?.isSelected == true || row?.hovering == true
        for button in [first, more] { button.showAction(visible) }
    }

    static func renewWidth(_ theme: Theme) -> CGFloat {
        let title = NSAttributedString(string: L("ui-costs-renewed"), attributes: [.font: theme.font(.small)])
        return title.size().width + 4 * theme.spacing(1) + CGFloat(theme.metrics.h24)
    }

    @objc private func clicked(_ sender: NSButton) {
        onAction?(sender === more ? .more : action.map(Button.action) ?? .edit, sender)
    }

    override func layout() {
        super.layout()
        let y = (bounds.height - size) / 2
        more.frame = NSRect(x: bounds.width - inset - size, y: y, width: size, height: size)
        let width = first.image == nil ? min(more.frame.minX, first.attributedTitle.size().width + 2 * inset) : size
        first.frame = NSRect(x: more.frame.minX - width, y: y, width: width, height: size)
    }
}
