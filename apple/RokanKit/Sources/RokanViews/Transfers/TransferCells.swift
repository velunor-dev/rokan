// Reusable transfer cells. Buttons are reused by position and can be rebound while AppKit tracks a press.
// Keep the original row ID and action through mouse-up. TransferActions checks whether they are still valid.
import AppKit
import RokanCore
import RokanKit

extension TransferRow {
    var statusColor: ThemeColorName {
        switch tone {
        case .alert: .statusAlert
        case .warning: .statusWarn
        case .normal: .textSecondary
        }
    }
}

extension TransferDirection {
    @MainActor var label: String { L(self == .download ? "ui-transfers-download" : "ui-transfers-upload") }
}

final class TransferDirectionCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("transfer-direction")
    let icon = NSImageView()

    override init(frame: NSRect) {
        super.init(frame: frame)
        addSubview(icon)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ direction: TransferDirection, theme: Theme) {
        icon.image = .icon(direction == .download ? .arrowDown : .arrowUp, size: CGFloat(theme.metrics.iconSmall))
        icon.contentTintColor = theme.nsColor(.textSecondary)
        icon.setAccessibilityLabel(direction.label)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let size = icon.intrinsicContentSize
        icon.frame = NSRect(x: (bounds.width - size.width) / 2, y: (bounds.height - size.height) / 2, width: size.width, height: size.height)
    }
}

final class TransferRowView: HostRowView {
    override var isSelected: Bool { didSet { updateActions() } }
    override func mouseEntered(with event: NSEvent) { highlighted = true; updateActions() }
    override func mouseExited(with event: NSEvent) { highlighted = false; updateActions() }

    override init(frame: NSRect) {
        super.init(frame: frame)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.inVisibleRect, .activeInKeyWindow, .mouseEnteredAndExited], owner: self))
    }

    required init?(coder: NSCoder) { nil }

    override func prepareForReuse() {
        super.prepareForReuse()
        highlighted = false
    }

    override func didAddSubview(_ subview: NSView) {
        super.didAddSubview(subview)
        updateActions()
    }

    private func updateActions() {
        for case let cell as TransferActionsCell in subviews {
            cell.showControls(highlighted || isSelected)
        }
    }

    var percent: UInt32? {
        didSet { if oldValue != percent { needsDisplay = true } }
    }

    override func drawBackground(in dirtyRect: NSRect) {
        super.drawBackground(in: dirtyRect)
        if !isSelected { fillProgress() }
    }

    override func drawSelection(in dirtyRect: NSRect) {
        super.drawSelection(in: dirtyRect)
        fillProgress()
    }

    private func fillProgress() {
        guard let theme, let percent else { return }
        theme.nsColor(.buttonPrimary).withAlphaComponent(0.08).setFill()
        var rect = bounds
        rect.size.width *= CGFloat(percent) / 100
        rect.fill()
    }
}

final class TransferProgressCell: NSTableCellView {
    struct Content: Equatable {
        let percent: UInt32?
        let eta: String
        let status: String
        let statusColor: ThemeColorName
        let note: String
    }

    static let reuse = NSUserInterfaceItemIdentifier("transfer-progress")
    private(set) var content: Content?
    private var theme: Theme?

    override init(frame: NSRect) {
        super.init(frame: frame)
        clipsToBounds = true
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
    }

    required init?(coder: NSCoder) {
        nil
    }

    static func progress(_ row: TransferRow) -> UInt32? {
        [.preparing, .running, .verifying, .reconnecting].contains(row.state) ? row.percent : nil
    }

    func show(_ row: TransferRow, theme: Theme) {
        let moving = Self.progress(row) != nil
        let content = Content(
            percent: moving ? row.percent : nil, eta: moving ? row.eta : "", status: row.status,
            statusColor: row.statusColor, note: row.note
        )
        guard content != self.content || theme != self.theme else { return }
        self.content = content
        self.theme = theme
        let percent = content.percent.map { "\($0)%" } ?? ""
        setAccessibilityValue([percent, content.status].filter { !$0.isEmpty }.joined(separator: " "))
        let tip = [percent, content.eta, content.status, content.note].filter { !$0.isEmpty }.joined(separator: " · ")
        setRokanTooltip(tip, theme: theme)
        needsDisplay = true
    }

    static func layout(
        _ content: Content, theme: Theme, in bounds: NSRect
    ) -> [(text: String, attributes: [NSAttributedString.Key: Any], frame: NSRect)] {
        let pad = theme.spacing(1)
        let run = { (text: String, font: NSFont, color: ThemeColorName) in
            let attributes: [NSAttributedString.Key: Any] = [.font: font, .foregroundColor: theme.nsColor(color)]
            return (text: text, attributes: attributes, size: (text as NSString).size(withAttributes: attributes))
        }
        let progress = content.percent.map { [run("\($0)%", theme.font(.mono), .text), run(content.eta.isEmpty ? "" : "· " + content.eta, theme.font(.mono), .textTertiary)] } ?? []
        let runs = (progress + [run(content.status, theme.font(.body), content.statusColor)]).filter { !$0.text.isEmpty }
        var x = pad
        var texts: [(text: String, attributes: [NSAttributedString.Key: Any], frame: NSRect)] = []
        for run in runs {
            texts.append((run.text, run.attributes, NSRect(origin: NSPoint(x: x, y: (bounds.height - run.size.height) / 2), size: run.size)))
            x += run.size.width + pad
        }
        return texts
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        for text in Self.layout(content, theme: theme, in: bounds) {
            (text.text as NSString).draw(at: text.frame.origin, withAttributes: text.attributes)
        }
    }
}

final class TransferActionButton: RowActionButton {
    var shown: (row: String, action: TransferAction)? {
        didSet {
            if oldValue?.row != shown?.row || oldValue?.action != shown?.action { resetAction() }
        }
    }
    private(set) var pressed: (row: String, action: TransferAction)?

    override func mouseDown(with event: NSEvent) {
        press { super.mouseDown(with: event) }
    }

    func press(_ tracking: () -> Void) {
        pressed = shown
        defer { pressed = nil }
        tracking()
    }
}

final class TransferActionsCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("transfer-actions")
    private(set) var buttons: [TransferActionButton] = []
    private var size: CGFloat = 0
    var onAction: (@MainActor (TransferAction, String) -> Void)?

    func show(_ row: TransferRow, theme: Theme) {
        let actions = TransferActions.buttons(row)
        while buttons.count < actions.count {
            let button = TransferActionButton()
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.imageScaling = .scaleProportionallyDown
            button.target = self
            button.action = #selector(clicked(_:))
            addSubview(button)
            buttons.append(button)
        }
        while buttons.count > actions.count {
            buttons.removeLast().removeFromSuperview()
        }
        let glyph = CGFloat(theme.metrics.iconSmall)
        for (button, action) in zip(buttons, actions) {
            let (title, name, icon) = TransferActions.label(action)
            button.shown = (row.id, action)
            let text = action == .resolve || action == .retry
            button.imagePosition = text ? .noImage : .imageOnly
            button.font = theme.font(.small)
            button.title = text ? title : ""
            button.image = text ? nil : .icon(icon, size: glyph)
            button.setRokanTooltip(title, theme: theme)
            button.setAccessibilityLabel(title)
            button.setAccessibilityIdentifier("transfer-\(name)-\(row.id)")
            button.contentTintColor = theme.nsColor(.textSecondary)
        }
        if let row = superview as? TransferRowView { showControls(row.highlighted || row.isSelected) }
        size = CGFloat(theme.metrics.h24)
        needsLayout = true
    }

    func showControls(_ visible: Bool) {
        for button in buttons { button.showAction(visible || !button.title.isEmpty) }
    }

    @objc private func clicked(_ sender: TransferActionButton) {
        guard let press = sender.pressed ?? sender.shown else { return }
        onAction?(press.action, press.row)
    }

    override func layout() {
        super.layout()
        var x = bounds.width
        for button in buttons.reversed() {
            let width = button.title.isEmpty ? size : max(size, button.intrinsicContentSize.width)
            x -= width
            button.frame = NSRect(x: x, y: (bounds.height - size) / 2, width: width, height: size)
        }
    }
}
