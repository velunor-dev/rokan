// Reusable forward table cells. Send the requested switch state to ForwardActions so a refresh cannot reverse
// the user's intent. Keep full failure details available to VoiceOver and pointer users even when truncated.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct ForwardSwitch: View {
    let id: String
    let name: String
    let on: Bool
    let store: ForwardsStore
    let starting: Bool
    let settings: SettingsStore
    let window: WindowState
    let toggle: @MainActor (Bool) -> Void

    var identifier: String {
        "forward-toggle-\(id)"
    }

    var body: some View {
        let theme = settings.theme
        let size = CGFloat(theme.metrics.icon)
        HStack(spacing: 0) {
            Toggle(name, isOn: Binding(get: { store.pendingSwitches[id] ?? on }, set: { toggle($0) }))
                .toggleStyle(RokanToggle())
                .labelsHidden()
                .accessibilityIdentifier(identifier)
            if starting {
                Spinner()
                    .frame(width: size, height: size)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .modifier(MotionSetting())
        .environment(settings)
        .environment(window)
    }
}

final class ForwardToggleCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("forward-toggle")
    private(set) var hosting: NSHostingView<ForwardSwitch>?

    var on: Bool {
        hosting?.rootView.on == true
    }

    var spinning: Bool {
        hosting?.rootView.starting == true
    }

    func toggle() {
        guard let hosting else { return }
        hosting.rootView.toggle(!hosting.rootView.on)
    }

    func show(_ view: ForwardSwitch) {
        if let hosting {
            hosting.rootView = view
            return
        }
        let hosting = NSHostingView(rootView: view)
        hosting.sizingOptions = []
        hosting.frame = bounds
        hosting.autoresizingMask = [.width, .height]
        addSubview(hosting)
        self.hosting = hosting
    }
}

final class ForwardKindCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("forward-kind")
    private var hosting: NSHostingView<AnyView>?

    func show(_ text: String, settings: SettingsStore) {
        setAccessibilityElement(true)
        setAccessibilityRole(.staticText)
        setAccessibilityLabel(text)
        let mark = AnyView(Mark(text: text).accessibilityHidden(true).padding(.leading, settings.theme.spacing(1))
            .frame(maxWidth: .infinity, alignment: .leading).environment(settings))
        if let hosting {
            hosting.rootView = mark
            return
        }
        let hosting = NSHostingView(rootView: mark)
        hosting.sizingOptions = []
        hosting.frame = bounds
        hosting.autoresizingMask = [.width, .height]
        addSubview(hosting)
        self.hosting = hosting
    }
}

final class ForwardHostCell: TextCell {
    static let reuse = NSUserInterfaceItemIdentifier("forward-host")
    private var theme: Theme?
    private var connected = false

    func show(_ host: String, connected: Bool, theme: Theme) {
        self.theme = theme
        self.connected = connected
        show(host, font: theme.font(.body), color: theme.nsColor(.textSecondary), theme: theme)
        label.spoken = host + " · " + L(connected ? "ui-host-status-connected" : "ui-forwards-disconnected")
        needsDisplay = true
    }

    override func layout() {
        super.layout()
        guard let theme else { return }
        let offset = theme.spacing(2) + theme.spacing(1)
        label.frame.origin.x += offset
        label.frame.size.width = max(0, label.frame.width - offset)
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let theme else { return }
        StatusCell.dot(connected ? .connected(sessions: 1) : .idle, in: bounds, theme: theme)
    }
}

final class ForwardStatusCell: NSTableCellView {
    static let reuse = NSUserInterfaceItemIdentifier("forward-status")
    let label = NSTextField(labelWithString: "")
    private let icon = NSImageView()
    private let retry = NSButton()
    var retryAction: (() -> Void)?

    @objc private func restart() { retryAction?() }
    private var inset: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        label.lineBreakMode = .byTruncatingTail
        icon.setAccessibilityElement(false)
        retry.isBordered = false
        retry.target = self
        retry.action = #selector(restart)
        addSubview(retry)
        addSubview(icon)
        addSubview(label)
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ row: ForwardRow, theme: Theme) {
        let warn = row.state == .failed || row.state == .reconnecting
        label.stringValue = row.status
        retry.title = L("ui-retry")
        retry.font = theme.font(.small)
        retry.isHidden = row.state != .failed
        label.setRokanTooltip(row.detail, theme: theme)
        label.font = theme.font(.body)
        label.textColor = theme.nsColor(warn ? .statusWarn : row.state == .stopped ? .textSecondary : .text)
        icon.isHidden = !warn
        icon.image = .icon(.warningFill, size: CGFloat(theme.metrics.caption))
        icon.contentTintColor = theme.nsColor(.statusWarn)
        inset = theme.spacing(1)
        needsLayout = true
    }

    override func layout() {
        super.layout()
        let size = icon.isHidden ? .zero : icon.intrinsicContentSize
        icon.frame = NSRect(x: inset, y: (bounds.height - size.height) / 2, width: size.width, height: size.height)
        let x = icon.isHidden ? inset : icon.frame.maxX + inset
        let height = label.intrinsicContentSize.height
        let width = retry.isHidden ? 0 : retry.intrinsicContentSize.width + inset
        retry.frame = NSRect(x: bounds.width - width, y: 0, width: width, height: bounds.height)
        label.frame = NSRect(x: x, y: (bounds.height - height) / 2, width: max(bounds.width - x - inset - width, 0), height: height)
    }
}

final class ForwardRowView: HostRowView {
    private(set) var hovering = false {
        didSet {
            for case let cell as ForwardActionsCell in subviews { cell.alphaValue = hovering ? 1 : 0 }
        }
    }

    override init(frame: NSRect) {
        super.init(frame: frame)
        addTrackingArea(NSTrackingArea(rect: .zero, options: [.inVisibleRect, .activeInKeyWindow, .mouseEnteredAndExited], owner: self))
    }

    required init?(coder: NSCoder) { nil }

    override func mouseEntered(with event: NSEvent) { hovering = true }
    override func mouseExited(with event: NSEvent) { hovering = false }
    override func prepareForReuse() {
        super.prepareForReuse()
        hovering = false
    }
}

final class ForwardActionsCell: NSTableCellView {
    enum Button {
        case copy, open, edit, more
    }

    static let reuse = NSUserInterfaceItemIdentifier("forward-actions")
    let copy = NSButton()
    let open = NSButton()
    let edit = NSButton()
    let more = NSButton()
    var onAction: (@MainActor (Button, NSView) -> Void)?
    private(set) var copied = false
    private var size: CGFloat = 0

    override init(frame: NSRect) {
        super.init(frame: frame)
        for button in [copy, open, edit, more] {
            button.isBordered = false
            button.imagePosition = .imageOnly
            button.imageScaling = .scaleProportionallyDown
            button.target = self
            button.action = #selector(clicked(_:))
            addSubview(button)
        }
    }

    required init?(coder: NSCoder) {
        nil
    }

    func show(_ row: ForwardRow, menu: [ForwardMenuItem], copied: Bool, theme: Theme) {
        let enabled = { (action: ForwardAction) in menu.contains { $0.action == action && $0.enabled } }
        let set = { (button: NSButton, name: Icon, label: String, identifier: String, on: Bool) in
            button.image = .icon(name, size: CGFloat(theme.metrics.iconSmall))
            button.setAccessibilityLabel(label)
            button.setRokanTooltip(label, theme: theme)
            button.setAccessibilityIdentifier("\(identifier)-\(row.id)")
            button.isEnabled = on
            button.contentTintColor = theme.nsColor(on ? .textSecondary : .textTertiary)
        }
        self.copied = copied
        set(copy, copied ? .check : .copy, L("ui-host-action-copy-address"), "forward-copy", enabled(.copyAddress))
        if copied { copy.contentTintColor = theme.nsColor(.statusOk) }
        set(open, .globe, L("ui-forward-action-open"), "forward-open", enabled(.openInBrowser))
        open.isHidden = !menu.contains { $0.action == .openInBrowser }
        set(edit, .pencilSimple, L("ui-host-action-edit"), "forward-edit", enabled(.edit))
        set(more, .dotsThree, L("ui-more"), "forward-more", true)
        size = CGFloat(theme.metrics.h24)
        needsLayout = true
    }

    override func viewDidMoveToSuperview() {
        super.viewDidMoveToSuperview()
        alphaValue = (superview as? ForwardRowView)?.hovering == true ? 1 : 0
    }

    @objc private func clicked(_ sender: NSButton) {
        let button: Button = switch sender {
        case copy: .copy
        case open: .open
        case edit: .edit
        default: .more
        }
        onAction?(button, sender)
    }

    override func layout() {
        super.layout()
        var x = bounds.width
        for button in [more, edit, open, copy] where !button.isHidden {
            x -= size
            button.frame = NSRect(x: x, y: (bounds.height - size) / 2, width: size, height: size)
        }
    }
}
