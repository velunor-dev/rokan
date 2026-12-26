// Reusable AppKit host cells. Put identifiers on cell content because NSTableView supplies its own accessible
// rows. Override the spoken value because NSTextField otherwise returns its text. Include status with the name
// even when the status column is hidden.
//
// Bind mouse presses to the displayed host and action across reloads. Limit a shared resource label to the first
// contiguous run of bars so column reordering cannot cover unrelated data.
// ProcessUsageCell supplies a clamped permille fraction. Cache its fixed scale once across all rows.
import AppKit
import RokanCore
import RokanKit

enum UsageColumn {
    static let bars: Set<String> = ["cpu", "memory", "disk"]
    static let texts: Set<String> = ["os", "load", "network", "latency", "uptime", "kernel"]
    static let all = bars.union(texts)
}

struct UsageContent: Equatable {
    let text: String
    let fraction: Double?
    let level: MonitorLevel
    let note: String
    let label: String
    let value: String

    var icon: String?
    var stale = false

    static func reading(_ usage: HostUsage?, of row: HostRow) -> HostUsage? {
        switch row.status {
        case .connected, .idle: usage?.failure.isEmpty == false ? nil : usage
        default: nil
        }
    }

    @MainActor static func make(_ usage: HostUsage?, column: String, title: String) -> UsageContent? {
        guard let usage else { return nil }
        let stale = usage.stale && column != "os" && column != "kernel"
        let note = stale ? L("ui-monitor-stale") : usage.note
        let (text, permille, reported): (String, UInt16?, MonitorLevel) = switch column {
        case "cpu": (usage.cpuText, usage.cpu, usage.cpuReadingLevel)
        case "memory": (usage.memoryText, usage.memory, usage.memoryReadingLevel)
        case "disk": (usage.diskText, usage.disk, usage.diskReadingLevel)
        case "load": (usage.loadText, nil, .normal)
        case "network": (usage.networkText, nil, .normal)
        case "kernel": (usage.kernelText, nil, .normal)
        case "os": (usage.osShortText, nil, .normal)
        case "latency": (usage.latencyText, nil, usage.latencyHigh ? .high : .normal)
        default: (usage.uptimeText, nil, .normal)
        }
        guard !text.isEmpty else {
            let dash = MonitorDisplay.dash
            return UsageContent(text: dash, fraction: nil, level: .normal, note: note, label: title, value: dash, stale: stale)
        }
        if column == "os" {
            let note = usage.osHint
            let icon = usage.osLogo.flatMap(DistroLogo.name)
            return UsageContent(text: icon == nil ? text : usage.osVersion, fraction: nil, level: .normal, note: note, label: title,
                                value: usage.osText.isEmpty ? text : usage.osText, icon: icon)
        }
        let fraction = permille.map { Double($0) / 1000 }
        let level = reported
        return UsageContent(
            text: text, fraction: fraction, level: level, note: note, label: title,
            value: MonitorPanel.spoken(text, level), stale: stale
        )
    }
}

final class SpokenLabel: NSTextField {
    var expansionTheme: Theme?
    var spoken: String?

    override func layout() {
        super.layout()
        guard let theme = expansionTheme else { return }
        setRokanTooltip(stringValue, theme: theme, when: .truncated)
    }

    override func accessibilityValue() -> String? {
        spoken ?? super.accessibilityValue()
    }
}

class TextCell: NSTableCellView {
    static let text = NSUserInterfaceItemIdentifier("text")
    static let section = NSUserInterfaceItemIdentifier("section")
    static let usage = NSUserInterfaceItemIdentifier("usage-text")
    let label = SpokenLabel(labelWithString: "")
    private var inset: CGFloat = 0
    private(set) var bound: (host: String, column: String)?
    private(set) var usage: UsageContent?
    private var iconSlot: CGFloat = 0
    private var tipTheme: Theme?

    init(identifier: NSUserInterfaceItemIdentifier) {
        super.init(frame: .zero)
        self.identifier = identifier
        label.lineBreakMode = .byTruncatingTail
        label.allowsExpansionToolTips = false
        addSubview(label)
        textField = label
    }

    required init?(coder: NSCoder) {
        nil
    }

    static func text(_ host: HostRow, column: String) -> String {
        switch column {
        case "name": host.name
        case "host": host.user.isEmpty ? host.host : "\(host.user)@\(host.host)"
        case "user": host.user
        case "port": String(host.port)
        case "group": host.group
        case "last_used": host.lastUsed
        case "auth": host.auth
        default: ""
        }
    }

    @discardableResult func show(_ text: String, font: NSFont, color: NSColor, theme: Theme, identifier: String? = nil) -> Bool {
        if self.identifier != Self.usage { label.expansionTheme = theme }
        label.setAccessibilityIdentifier(identifier)
        guard text != label.stringValue || font != label.font || color != label.textColor || theme.spacing(1) != inset else { return false }
        label.stringValue = text
        label.font = font
        label.textColor = color
        inset = theme.spacing(1)
        needsLayout = true
        return true
    }

    @discardableResult func show(_ content: UsageContent?, host: String?, column: String, theme: Theme) -> Bool {
        tipTheme = theme
        bound = host.map { ($0, column) }
        if column == "os", let name = content?.icon, let image = DistroLogo.images[name] {
            if imageView == nil {
                let view = NSImageView()
                view.setAccessibilityElement(false)
                addSubview(view)
                imageView = view
            }
            imageView?.image = image
            imageView?.contentTintColor = theme.nsColor(DistroLogo.color(name))
            iconSlot = CGFloat(theme.metrics.iconSmall) + theme.spacing(1)
        } else {
            imageView?.image = nil
            iconSlot = 0
        }
        let font = column == "os" ? theme.font(.body) : theme.font(.numeric)
        label.alignment = column == "os" || column == "kernel" ? .left : .right
        let color: ThemeColorName = content?.stale == true ? .textTertiary : content?.level == .high ? .statusWarn : .textSecondary
        let drawn = show(content?.text ?? "", font: font, color: theme.nsColor(color), theme: theme)
        guard content != usage else { return drawn }
        usage = content
        label.setAccessibilityLabel(content?.label)
        label.spoken = content?.value
        label.setAccessibilityHelp(content.flatMap { $0.note.isEmpty ? nil : $0.note })
        tip()
        needsLayout = true
        return true
    }

    override func layout() {
        super.layout()
        let height = label.intrinsicContentSize.height
        label.frame = NSRect(x: inset + iconSlot, y: (bounds.height - height) / 2, width: max(bounds.width - 2 * inset - iconSlot, 0), height: height)
        if iconSlot > 0 {
            let size = iconSlot - inset
            imageView?.frame = NSRect(x: inset, y: (bounds.height - size) / 2, width: size, height: size)
        }
        if identifier == Self.usage { tip() }
    }

    private func tip() {
        guard let theme = tipTheme else { return }
        let cut = label.intrinsicContentSize.width > label.frame.width
        let tip = [cut ? usage?.text : nil, usage?.note].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: "\n")
        setRokanTooltip(tip, theme: theme)
    }
}

final class UsageCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("usage")
    private(set) var bound: (host: String, column: String)?
    private(set) var content: UsageContent?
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

    @discardableResult func show(_ content: UsageContent?, host: String?, column: String, theme: Theme) -> Bool {
        bound = host.map { ($0, column) }
        guard content != self.content || theme != self.theme else { return false }
        self.content = content
        self.theme = theme
        let note = content.flatMap { $0.note.isEmpty ? nil : $0.note }
        setRokanTooltip(note, theme: theme)
        setAccessibilityLabel(content?.label)
        setAccessibilityValue(content?.value)
        needsDisplay = true
        return true
    }

    var attributes: [NSAttributedString.Key: Any] {
        guard let theme, let content else { return [:] }
        let alert = content.level == .alert
        let font = theme.font(.numeric, weight: alert ? .semibold : .regular)
        return [.font: font, .foregroundColor: theme.nsColor(content.stale ? .textTertiary : alert ? .textAlert : MonitorDisplay.color(content.level))]
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let content else { return }
        let pad = theme.spacing(1)
        let attributes = attributes
        let text = content.text as NSString
        let size = text.size(withAttributes: attributes)
        let x = bounds.width - pad - size.width
        text.draw(at: NSPoint(x: x, y: (bounds.height - size.height) / 2), withAttributes: attributes)
        guard let fraction = content.fraction else { return }
        let height = CGFloat(theme.metrics.progressHeight)
        let width = min(CGFloat(theme.metrics.progressWidth), x - 2 * pad)
        guard width > 0 else { return }
        let track = NSRect(x: pad, y: (bounds.height - height) / 2, width: width, height: height)
        let selected = (superview as? OverviewRowView)?.filled == true
        let trackColor = theme.nsColor(.track)
        (selected ? trackColor.withAlphaComponent(0.21) : trackColor).setFill()
        NSBezierPath(roundedRect: track, xRadius: height / 2, yRadius: height / 2).fill()
        var fill = track
        fill.size.width = track.width * min(fraction, 1)
        theme.nsColor(content.stale ? .textTertiary : content.level == .normal ? .data : MonitorDisplay.color(content.level)).setFill()
        NSBezierPath(roundedRect: fill, xRadius: height / 2, yRadius: height / 2).fill()
    }
}

final class TagsCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("tags")
    private var tags: [String] = []
    private var theme: Theme?

    func show(_ tags: [String], theme: Theme) {
        guard tags != self.tags || theme != self.theme else { return }
        self.tags = tags
        self.theme = theme
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
        setAccessibilityLabel(tags.joined(separator: ", "))
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme else { return }
        let pad = theme.spacing(1)
        let radius = CGFloat(theme.metrics.radius)
        let attributes: [NSAttributedString.Key: Any] = [.font: theme.font(.small), .foregroundColor: theme.nsColor(.textSecondary)]
        var x = pad
        for tag in tags {
            let size = (tag as NSString).size(withAttributes: attributes)
            let chip = NSRect(x: x, y: (bounds.height - size.height) / 2 - 1, width: size.width + 2 * pad, height: size.height + 2)
            guard chip.maxX <= bounds.width - pad else { break }
            theme.nsColor(.panelRaised).setFill()
            NSBezierPath(roundedRect: chip, xRadius: radius, yRadius: radius).fill()
            (tag as NSString).draw(at: NSPoint(x: chip.minX + pad, y: chip.minY + 1), withAttributes: attributes)
            x = chip.maxX + pad
        }
    }
}

final class StatusCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("status")
    private var status: HostStatus?
    private var statusText: String?
    private var theme: Theme?
    private var language: String?

    func show(_ host: HostRow?, theme: Theme) {
        let status = host?.status
        let language = Labels.shared.language
        guard status != self.status || theme != self.theme || language != self.language || host?.statusText != statusText else { return }
        statusText = host?.statusText
        self.status = status
        self.theme = theme
        self.language = language
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
        setAccessibilityLabel(statusText)
        setRokanTooltip(statusText, theme: theme)
        needsDisplay = true
    }

    static func tint(_ status: HostStatus) -> ThemeColorName {
        switch status {
        case .connecting: .textTertiary
        case .reconnecting: .statusWarn
        default: .textAlert
        }
    }

    func caption(_ status: HostStatus) -> (text: String, color: ThemeColorName)? {
        switch status {
        case .connected(let sessions) where sessions > 1: (labelCount(id: "ui-host-sessions-n", n: sessions), .textSecondary)
        case .connected, .idle: nil
        default: statusText.map { ($0, Self.tint(status)) }
        }
    }

    @discardableResult static func dot(_ status: HostStatus, in bounds: NSRect, theme: Theme) -> NSRect {
        let size = theme.spacing(1)
        let dot = NSRect(x: bounds.minX + theme.spacing(2), y: bounds.midY - size / 2, width: size, height: size)
        switch DotStyle.host(status) {
        case .filled(let color):
            theme.nsColor(color).setFill()
            NSBezierPath(ovalIn: dot).fill()
        case .hollow(let color):
            theme.nsColor(color).setStroke()
            NSBezierPath(ovalIn: dot.insetBy(dx: 0.5, dy: 0.5)).stroke()
        case .spinner, .symbol:
            break
        }
        return dot
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let status else { return }
        let dot = Self.dot(status, in: bounds, theme: theme)
        if DotStyle.host(status) == .spinner {
            theme.nsColor(Self.tint(status)).setStroke()
            NSBezierPath(ovalIn: dot.insetBy(dx: 0.5, dy: 0.5)).stroke()
        }
        guard let (string, color) = caption(status) else { return }
        let attributes: [NSAttributedString.Key: Any] = [.font: theme.font(.small), .foregroundColor: theme.nsColor(color)]
        let height = (string as NSString).size(withAttributes: attributes).height
        (string as NSString).draw(at: NSPoint(x: dot.maxX + theme.spacing(1), y: (bounds.height - height) / 2), withAttributes: attributes)
    }
}

class HostRowView: NSTableRowView {
    static let reuse = NSUserInterfaceItemIdentifier("row")
    var theme: Theme?
    var retired = false
    var highlighted = false {
        didSet { if oldValue != highlighted { needsDisplay = true } }
    }

    override func hitTest(_ point: NSPoint) -> NSView? {
        retired ? nil : super.hitTest(point)
    }

    override func prepareForReuse() {
        super.prepareForReuse()
        retired = false
    }

    override func drawBackground(in dirtyRect: NSRect) {
        guard let theme else { return }
        theme.nsColor(highlighted ? .hoverRow : isGroupRowStyle ? .panel : .background).setFill()
        dirtyRect.fill()
        let line = CGFloat(theme.metrics.separator)
        theme.nsColor(.hairline).setFill()
        NSRect(x: 0, y: isFlipped ? bounds.maxY - line : 0, width: bounds.width, height: line).fill()
    }

    override func drawSelection(in dirtyRect: NSRect) {
        guard let theme else { return }
        theme.nsColor(.selectionRow).setFill()
        dirtyRect.fill()
    }
}

final class BatchCheck: NSButton {
    private var change: (() -> Void)?

    init() {
        super.init(frame: .zero)
        setButtonType(.switch)
        title = ""
        allowsMixedState = true
        target = self
        action = #selector(toggle)
    }

    required init?(coder: NSCoder) { nil }

    func show(_ ids: [String], model: BatchState, title: String, identifier: String) {
        let count = ids.lazy.filter { model.checked.contains($0) }.count
        state = count == 0 ? .off : count == ids.count ? .on : .mixed
        isEnabled = !ids.isEmpty
        setAccessibilityLabel(title)
        setAccessibilityIdentifier(identifier)
        change = { model.toggle(ids) }
    }

    @objc private func toggle() { change?() }
}

class CheckableCell: TextCell {
    private var check: BatchCheck?
    private(set) var leading: CGFloat = 0

    func batch(_ model: BatchState?, ids: [String], name: String, theme: Theme) {
        if let model {
            let button = check ?? BatchCheck()
            if check == nil { addSubview(button) }
            check = button
            leading = CGFloat(theme.metrics.h24)
            button.show(ids, model: model, title: L("ui-batch-select", ["name": name]), identifier: self is SectionCell ? "batch-group-\(name)" : "batch-check-\(ids.first ?? name)")
        } else {
            check?.removeFromSuperview()
            check = nil
            leading = 0
        }
        needsLayout = true
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        guard let check else { return }
        check.frame = NSRect(x: label.frame.minX, y: (bounds.height - leading) / 2, width: leading, height: leading)
        label.frame.origin.x += leading
        label.frame.size.width = max(0, label.frame.width - leading)
    }
}

final class SectionCell: CheckableCell {
    let toggle = NSButton()
    private let chevron = NSImageView()
    var onToggle: (@MainActor () -> Void)?
    private var size: CGFloat = 0

    init() {
        super.init(identifier: TextCell.section)
        chevron.setAccessibilityElement(false)
        addSubview(chevron)
        toggle.isBordered = false
        toggle.title = ""
        toggle.target = self
        toggle.action = #selector(flip)
        addSubview(toggle)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ title: String, identifier: String, collapsed: Bool, theme: Theme, motion: Motion? = nil) {
        show(title, font: theme.font(.small), color: theme.nsColor(.textTertiary), theme: theme, identifier: identifier)
        let name = L(collapsed ? "ui-group-expand" : "ui-group-collapse")
        chevron.image = .icon(collapsed ? .caretRight : .caretDown, size: CGFloat(theme.metrics.caption))
        chevron.contentTintColor = theme.nsColor(.textTertiary)
        toggle.setRokanTooltip(name, theme: theme)
        toggle.setAccessibilityLabel(name)
        toggle.setAccessibilityIdentifier("\(identifier)-toggle")
        size = theme.spacing(3)
        needsLayout = true
        turn(open: !collapsed, motion: motion)
    }

    private func turn(open: Bool, motion: Motion?) {
        guard let motion, let layer = chevron.layer, let turn = motion.keyframes("transform") else {
            chevron.layer?.removeAnimation(forKey: "turn")
            return
        }
        let now = layer.presentation()?.value(forKeyPath: "transform.rotation.z") as? CGFloat ?? 0
        let start = now + (open ? 1 : -1) * CGFloat.pi / 2
        let (x, y) = (size * (0.5 - layer.anchorPoint.x), size * (0.5 - layer.anchorPoint.y))
        turn.values = (0...8).map { step in
            let spin = CATransform3DMakeRotation(start * CGFloat(8 - step) / 8, 0, 0, 1)
            return CATransform3DConcat(CATransform3DConcat(CATransform3DMakeTranslation(-x, -y, 0), spin), CATransform3DMakeTranslation(x, y, 0))
        }
        turn.duration = open ? motion.tokens.expand : motion.tokens.collapse
        turn.timingFunction = motion.tokens.enter.timingFunction
        layer.add(turn, forKey: "turn")
    }

    override func layout() {
        super.layout()
        chevron.frame = NSRect(x: label.frame.minX, y: (bounds.height - size) / 2, width: size, height: size)
        toggle.frame = NSRect(x: leading, y: 0, width: max(0, bounds.width - leading), height: bounds.height)
        label.frame.origin.x += size
        label.frame.size.width = max(label.frame.width - size, 0)
    }

    @objc private func flip() {
        onToggle?()
    }
}

final class NameCell: CheckableCell {
    var spinner: NSView? {
        didSet {
            oldValue?.removeFromSuperview()
            if let spinner { addSubview(spinner) }
            needsLayout = true
        }
    }

    var stale = false {
        didSet {
            guard stale != oldValue else { return }
            updateSpoken()
            needsLayout = true
            needsDisplay = true
        }
    }
    static let reuse = NSUserInterfaceItemIdentifier("name")
    private var status: HostStatus?
    private var statusText: String?
    private var theme: Theme?
    private var language: String?

    init() {
        super.init(identifier: Self.reuse)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ host: HostRow?, theme: Theme) {
        let connected = if case .connected? = host?.status { true } else { false }
        let body = theme.font(.body)
        show(
            host?.name ?? "", font: body,
            color: theme.nsColor(connected ? .textEmphasis : .textSecondary), theme: theme, identifier: host.map { "host-\($0.id)" }
        )
        label.lineBreakMode = .byTruncatingMiddle
        label.setAccessibilityLabel(host?.name)
        let language = Labels.shared.language
        guard host?.status != status || theme != self.theme || language != self.language || host?.statusText != statusText else { return }
        statusText = host?.statusText
        (status, self.theme, self.language) = (host?.status, theme, language)
        updateSpoken()
        needsLayout = true
        needsDisplay = true
    }

    private func updateSpoken() {
        label.spoken = statusText.map { $0 + (stale ? " · " + L("ui-monitor-stale") : "") }
    }

    override func layout() {
        super.layout()
        guard let theme else { return }
        let size = CGFloat(theme.metrics.iconSmall)
        spinner?.frame = NSRect(x: leading + theme.spacing(1), y: (bounds.height - size) / 2, width: size, height: size)
        let lead = spinner == nil ? theme.spacing(2) + theme.spacing(1) : size + theme.spacing(1)
        label.frame.origin.x += lead
        label.frame.size.width = max(label.frame.width - lead - (stale ? size + theme.spacing(1) : 0), 0)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme, let status else { return }
        StatusCell.dot(status, in: bounds.offsetBy(dx: leading, dy: 0), theme: theme)
        if stale {
            let side = CGFloat(theme.metrics.iconSmall)
            let x = label.frame.minX + min(label.frame.width, label.intrinsicContentSize.width) + theme.spacing(1)
            NSImage.icon(.clock, size: side, color: theme.nsColor(.textTertiary))
                .draw(in: NSRect(x: x, y: bounds.midY - side / 2, width: side, height: side))
        }
    }
}

enum HostRowAction: String {
    case terminal, files, more, connect, cancel, stop, edit, retry, fingerprint

    static func primary(_ status: HostStatus) -> HostRowAction {
        switch status {
        case .connected: .terminal
        case .idle: .connect
        case .connecting: .cancel
        case .reconnecting: .stop
        case .loginFailed: .edit
        case .failed: .retry
        case .hostKey: .fingerprint
        }
    }

    var label: String {
        switch self {
        case .terminal: "ui-nav-terminal"
        case .files: "ui-panel-files"
        case .more: "ui-more"
        case .connect: "ui-host-action-connect"
        case .cancel: "ui-cancel"
        case .stop: "ui-host-stop"
        case .edit: "ui-host-login-edit"
        case .retry: "ui-retry"
        case .fingerprint: "ui-host-key-review"
        }
    }

    var icon: Icon? {
        switch self {
        case .terminal: .terminalWindow
        case .files: .folder
        case .more: .dotsThree
        default: nil
        }
    }
}

final class HostRowActionButton: RowActionButton {
    var shown: (host: HostRow, action: HostRowAction)?
    private(set) var pressed: (host: HostRow, action: HostRowAction)?

    override func mouseDown(with event: NSEvent) {
        pressed = shown
        defer { pressed = nil }
        super.mouseDown(with: event)
    }
}

final class ActionsCell: NSTableCellView {
    private struct Key: Equatable {
        let host: HostRow
        let theme: Theme
        let language: String
        let batch: Bool
    }

    static let reuse = NSUserInterfaceItemIdentifier("actions")
    private(set) var buttons: [HostRowActionButton] = []
    private var key: Key?
    private var inset: CGFloat = 0
    var onAction: (@MainActor (HostRowAction, HostRow, NSButton) -> Void)?

    func show(_ host: HostRow?, theme: Theme, batch: Bool = false) {
        let key = host.map { Key(host: $0, theme: theme, language: Labels.shared.language, batch: batch) }
        guard key != self.key else { return }
        self.key = key
        buttons.forEach { $0.removeFromSuperview() }
        guard let host else {
            buttons = []
            return
        }
        let primary = HostRowAction.primary(host.status)
        let actions: [HostRowAction] = switch primary {
        case .terminal: batch ? [] : [.terminal, .files, .more]
        case .connect: batch ? [.connect] : [.connect, .more]
        default: [primary]
        }
        buttons = actions.map { action in
            let button = HostRowActionButton()
            let name = L(action.label)
            button.shown = (host, action)
            button.target = self
            button.action = #selector(clicked(_:))
            button.setAccessibilityLabel(name)
            button.setAccessibilityIdentifier("host-\(action.rawValue)-\(host.id)")
            if let icon = action.icon {
                button.setRokanTooltip(name, theme: theme)
                button.isBordered = false
                button.imagePosition = .imageOnly
                button.image = .icon(icon, size: CGFloat(theme.metrics.iconSmall))
                button.contentTintColor = theme.nsColor(.textSecondary)
            } else {
                button.isBordered = false
                button.wantsLayer = true
                button.layer?.backgroundColor = theme.nsColor(.control).cgColor
                button.layer?.borderColor = theme.nsColor(.border).cgColor
                button.layer?.borderWidth = CGFloat(theme.metrics.separator)
                button.layer?.cornerRadius = CGFloat(theme.metrics.radius)
                button.attributedTitle = NSAttributedString(
                    string: name, attributes: [.font: theme.font(.small), .foregroundColor: theme.nsColor(.textEmphasis)]
                )
            }
            addSubview(button)
            return button
        }
        inset = theme.spacing(1)
        reveal()
        needsLayout = true
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        reveal()
    }

    func reveal() {
        let row = superview as? OverviewRowView
        let visible = row?.isSelected == true || row?.hovering == true
        for button in buttons { button.showAction(visible || button.image == nil) }
    }

    @objc private func clicked(_ sender: HostRowActionButton) {
        guard let press = sender.pressed ?? sender.shown else { return }
        onAction?(press.action, press.host, sender)
    }

    override func layout() {
        super.layout()
        guard let theme = key?.theme else { return }
        let height = CGFloat(theme.metrics.h24)
        var x = bounds.width - inset
        for button in buttons.reversed() {
            let width = button.image == nil ? min(x, button.attributedTitle.size().width + 2 * theme.spacing(1)) : height
            x -= width
            button.frame = NSRect(x: x, y: (bounds.height - height) / 2, width: width, height: height)
        }
    }
}

final class OverviewRowView: HostRowView {
    static let overview = NSUserInterfaceItemIdentifier("overview-row")
    let merged = SpokenLabel(labelWithString: "")
    var host: HostRow?
    var checked: Bool? { didSet { if oldValue != checked { updateAppearance() } } }
    var filled: Bool { checked ?? isSelected }
    var hovering = false {
        didSet { updateAppearance() }
    }

    override var isSelected: Bool {
        didSet { updateAppearance() }
    }

    private func updateAppearance() {
        for cell in subviews {
            (cell as? ActionsCell)?.reveal()
            if cell is UsageCell { cell.needsDisplay = true }
        }
        needsDisplay = true
    }

    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }

    override func drawBackground(in dirtyRect: NSRect) {
        super.drawBackground(in: dirtyRect)
        if checked == true { super.drawSelection(in: dirtyRect) }
        else if checked == nil, hovering, host != nil, let theme {
            theme.nsColor(.hoverRow).setFill()
            dirtyRect.fill()
        }
    }

    override func drawSelection(in dirtyRect: NSRect) {
        if filled { super.drawSelection(in: dirtyRect) }
        guard let theme, let table = superview as? NSTableView, window?.firstResponder === table,
            table.selectedRow == table.row(for: self) else { return }
        let width = CGFloat(theme.metrics.accentLine)
        let path = NSBezierPath(rect: bounds.insetBy(dx: width / 2, dy: width / 2))
        path.lineWidth = width
        theme.nsColor(.statusInfo).setStroke()
        path.stroke()
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        merged.lineBreakMode = .byTruncatingTail
        merged.isHidden = true
        addSubview(merged)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.inVisibleRect, .activeInKeyWindow, .mouseEnteredAndExited], owner: self))
    }

    required init?(coder: NSCoder) { nil }

    func show(usage: HostUsage?) {
        guard let theme, let host else {
            merged.isHidden = true
            return
        }
        let text: String
        let color: ThemeColorName
        switch host.status {
        case .idle where usage == nil:
            text = host.lastUsed.isEmpty ? L("ui-host-never") : L("ui-host-last-connected", ["when": host.lastUsed])
            color = .textTertiary
        case .idle, .connected:
            guard let usage, !usage.failure.isEmpty else {
                merged.isHidden = true
                return
            }
            text = L("ui-monitor-error-row", ["reason": usage.failure])
            color = .textAlert
        default:
            text = host.statusText
            color = StatusCell.tint(host.status)
        }
        guard merged.isHidden || merged.stringValue != text || merged.font != theme.font(.body)
            || merged.textColor != theme.nsColor(color) else { return }
        merged.isHidden = false
        merged.stringValue = text
        merged.expansionTheme = theme
        merged.font = theme.font(.body)
        merged.textColor = theme.nsColor(color)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        guard !merged.isHidden, let theme, let table = superview as? NSTableView else { return }
        let shown = table.tableColumns.indices.filter { !table.tableColumns[$0].isHidden }
        let bar = { (index: Int) in UsageColumn.bars.contains(table.tableColumns[index].identifier.rawValue) }
        guard let first = shown.firstIndex(where: bar) else {
            merged.frame = .zero
            return
        }
        let run = shown[first...].prefix(while: bar)
        let span = table.rect(ofColumn: shown[first]).union(table.rect(ofColumn: run.last!))
        let inset = theme.spacing(1)
        let height = merged.intrinsicContentSize.height
        merged.frame = NSRect(x: span.minX + inset, y: (bounds.height - height) / 2, width: max(span.width - 2 * inset, 0), height: height)
    }
}
