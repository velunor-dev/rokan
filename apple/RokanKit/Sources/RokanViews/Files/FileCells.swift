// Reusable file cells. Include language in content identity because the kind label is localized. Put the row
// identifier on the name label for AppKit accessibility. Preserve the row ID and action through mouse tracking
// even if the button is rebound before release.
import AppKit
import RokanCore
import RokanKit

final class FileNameCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("file-name")
    let icon = NSImageView()
    let label = SpokenLabel(labelWithString: "")
    var spinner: NSView? {
        didSet {
            oldValue?.removeFromSuperview()
            if let spinner { addSubview(spinner) }
            icon.isHidden = spinner != nil || shown?.row == nil
            needsLayout = true
        }
    }
    private var shown: (row: FileRow?, theme: Theme, language: String)?

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.lineBreakMode = .byTruncatingTail
        label.allowsExpansionToolTips = false
        addSubview(icon)
        addSubview(label)
        textField = label
        imageView = icon
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ row: FileRow?, theme: Theme) {
        let language = Labels.shared.language
        if let shown, shown.row == row, shown.theme == theme, shown.language == language { return }
        shown = (row, theme, language)
        label.setAccessibilityIdentifier(row.map { "file-\($0.id)" })
        label.expansionTheme = theme
        label.stringValue = row?.name ?? ""
        label.font = theme.font(.body)
        label.textColor = theme.nsColor(row?.usable == false ? .textTertiary : .textEmphasis)
        icon.isHidden = spinner != nil || row == nil
        if let row {
            let (symbol, kind, color) = Self.icon(row.kind)
            icon.image = .icon(symbol, size: CGFloat(theme.metrics.icon))
            icon.setAccessibilityLabel(kind)
            icon.contentTintColor = theme.nsColor(row.usable ? color : .textTertiary)
        }
        needsLayout = true
    }

    static func icon(_ kind: FileKind) -> (Icon, String, ThemeColorName) {
        switch kind {
        case .folder: (.folder, L("ui-files-kind-folder"), .buttonPrimary)
        case .file: (.file, L("ui-files-kind-file"), .textSecondary)
        case .link: (.link, L("ui-files-kind-link"), .textSecondary)
        case .other: (.question, L("ui-files-kind-other"), .textSecondary)
        }
    }

    override func layout() {
        super.layout()
        let inset = shown?.theme.spacing(1) ?? 0
        let side = shown.map { CGFloat($0.theme.metrics.icon) } ?? 0
        icon.frame = NSRect(x: inset, y: (bounds.height - side) / 2, width: side, height: side)
        spinner?.frame = icon.frame
        let x = icon.frame.maxX + inset
        let height = label.intrinsicContentSize.height
        label.frame = NSRect(x: x, y: (bounds.height - height) / 2, width: max(bounds.width - x - inset, 0), height: height)
    }
}

enum FileRowAction {
    case open, edit, download, more
}

final class FileRowButton: RowActionButton {
    var shown: (row: String, action: FileRowAction)?
    private(set) var pressed: (row: String, action: FileRowAction)?

    override func mouseDown(with event: NSEvent) {
        pressed = shown
        defer { pressed = nil }
        super.mouseDown(with: event)
    }
}

final class FileActionsCell: NSTableCellView {
    private struct Key: Equatable {
        let row: String
        let actions: [FileRowAction]
        let theme: Theme
        let language: String
    }

    static let reuse = NSUserInterfaceItemIdentifier("file-actions")
    private(set) var buttons: [FileRowButton] = []
    private var key: Key?
    var onAction: (@MainActor (FileRowAction, String, NSView) -> Void)?
    var revealed = false {
        didSet { buttons.forEach { $0.showAction(revealed) } }
    }
    var enabled = false {
        didSet { buttons.forEach { $0.isEnabled = enabled } }
    }

    static func actions(_ row: FileRow) -> [FileRowAction] {
        guard row.usable else { return [] }
        return switch row.kind {
        case .folder: [.open, .more]
        case .file: [.edit, .download]
        case .link: [.download]
        case .other: []
        }
    }

    func show(_ row: FileRow?, theme: Theme) {
        let key = row.map { Key(row: $0.id, actions: Self.actions($0), theme: theme, language: Labels.shared.language) }
        guard key != self.key else { return }
        self.key = key
        buttons.forEach { $0.removeFromSuperview() }
        buttons = (key?.actions ?? []).map { action in
            let (icon, label, name): (Icon, String, String) = switch action {
            case .open: (.caretRight, "ui-files-action-open", "open")
            case .edit: (.pencilSimple, "ui-files-edit", "edit")
            case .download: (.trayArrowDown, "ui-files-download", "download")
            case .more: (.dotsThree, "ui-more", "more")
            }
            let button = FileRowButton()
            let title = L(label)
            button.shown = (key!.row, action)
            button.target = self
            button.action = #selector(clicked(_:))
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.setRokanTooltip(title, theme: theme)
            button.setAccessibilityLabel(title)
            button.setAccessibilityIdentifier("files-row-\(name)-\(key!.row)")
            button.image = .icon(icon, size: CGFloat(theme.metrics.iconSmall))
            button.contentTintColor = theme.nsColor(.textSecondary)
            button.isEnabled = enabled
            button.showAction(revealed)
            addSubview(button)
            return button
        }
        needsLayout = true
    }

    @objc private func clicked(_ sender: FileRowButton) {
        guard let press = sender.pressed ?? sender.shown else { return }
        onAction?(press.action, press.row, sender)
    }

    override func layout() {
        super.layout()
        guard let theme = key?.theme else { return }
        let side = CGFloat(theme.metrics.h24)
        var x = bounds.width - theme.spacing(1)
        for button in buttons.reversed() {
            x -= side
            button.frame = NSRect(x: x, y: (bounds.height - side) / 2, width: side, height: side)
        }
    }
}
