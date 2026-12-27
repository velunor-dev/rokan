// Dialog widths follow the large layout grid. Escape always cancels, including when Return also cancels.
// onExitCommand hears Escape only while something in the sheet has the focus, and many sheets open without any.
// cancelsOnEscape is a shortcut of the window instead: it works without a focus, and it leaves Escape to a dropdown or
// menu that is open. FormDialog has it for its close action, so its Cancel button needs no shortcut of its own.
// A dialog with a height keeps it: its fields fill the space between the header and the footer.
// A dialog that knows the height of its window scrolls its content when it would be taller, so its buttons stay in reach.
// AppKit may select the first field after SwiftUI's initial focus pass, when the sheet becomes key.
import AppKit
import RokanKit
import SwiftUI

extension View {
    func initialDialogFocus(_ focus: @escaping @MainActor () -> Void) -> some View {
        task { focus() }.background(DialogFocus(focus: focus).allowsHitTesting(false))
    }

    func cancelsOnEscape(_ cancel: (@MainActor () -> Void)?) -> some View {
        modifier(EscapeCancels(cancel: cancel))
    }
}

private struct EscapeCancels: ViewModifier {
    let cancel: (@MainActor () -> Void)?
    @State private var listOpen = false

    func body(content: Content) -> some View {
        content
            .backgroundPreferenceValue(DropdownKey.self) { request in
                Color.clear.onChange(of: request != nil, initial: true) { _, open in listOpen = open }
            }
            .background {
                Button { cancel?() } label: { EmptyView() }
                    .keyboardShortcut(cancel == nil || listOpen ? nil : .cancelAction)
                    .focusable(false)
                    .opacity(0)
                    .accessibilityHidden(true)
            }
    }
}

private struct DialogFocus: NSViewRepresentable {
    let focus: @MainActor () -> Void

    func makeNSView(context: Context) -> Listener { Listener() }
    func updateNSView(_ view: Listener, context: Context) { view.focus = focus }

    final class Listener: NSView {
        var focus: (@MainActor () -> Void)?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            NotificationCenter.default.removeObserver(self, name: NSWindow.didBecomeKeyNotification, object: nil)
            if let window {
                NotificationCenter.default.addObserver(self, selector: #selector(activate), name: NSWindow.didBecomeKeyNotification, object: window)
            }
        }

        @objc private func activate() {
            NotificationCenter.default.removeObserver(self, name: NSWindow.didBecomeKeyNotification, object: nil)
            focus?()
        }
    }
}

struct FittedScroll<Content: View>: View {
    let height: CGFloat
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let ring = settings.theme.spacing(1)
        ScrollView {
            content().frame(maxWidth: .infinity, alignment: .leading).padding(ring).overlayScrollers()
        }
        .scrollBounceBehavior(.basedOnSize)
        .frame(maxHeight: max(height, 0) + 2 * ring)
        .fixedSize(horizontal: false, vertical: true)
        .padding(-ring)
    }
}

struct ConfirmDialog: View {
    enum Width: Int {
        case standard = 14, technical = 15, destination = 16
    }

    let title: String
    let description: String
    let action: String
    let danger: Bool
    var width: Width = .standard
    var identifier = "dialog"
    var actionHelp: String?
    var busy = false
    var enabled = true
    var cancelTitle: String? = L("ui-cancel")
    var detail: AnyView?
    var windowHeight: CGFloat?
    var alternativeKind: ButtonKind = .text
    var alternative: (title: String, perform: () -> Void)?
    let cancel: () -> Void
    let confirm: () -> Void
    @Environment(SettingsStore.self) private var settings

    @FocusState private var cancelFocused: Bool

    var cancelShortcut: KeyboardShortcut { danger ? .defaultAction : .cancelAction }
    var confirmShortcut: KeyboardShortcut? { danger ? nil : .defaultAction }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            Text(title)
                .font(Font(theme.font(.dialogTitle)))
                .foregroundStyle(theme.color(.textEmphasis))
                .accessibilityAddTraits(.isHeader)
                .frame(minHeight: CGFloat(theme.metrics.h24))
            Group {
                if let windowHeight {
                    let frame = CGFloat(theme.metrics.h24 + theme.metrics.h32) + 3 * theme.spacing(4) + theme.spacing(1)
                    FittedScroll(height: windowHeight - 2 * theme.spacing(3) - frame) { content }
                } else {
                    content
                }
            }
            .padding(.top, theme.spacing(1))
            HStack(spacing: theme.spacing(danger ? 5 : 1)) {
                if let alternative {
                    Button(alternative.title, action: alternative.perform)
                        .buttonStyle(RokanButtonStyle(kind: alternativeKind))
                        .accessibilityIdentifier("\(identifier)-other")
                }
                Spacer(minLength: 0)
                if let cancelTitle {
                    Button(cancelTitle, role: .cancel, action: cancel)
                        .accessibilityIdentifier("\(identifier)-cancel")
                        .buttonStyle(RokanButtonStyle(kind: danger ? .primary : .secondary))
                        .keyboardShortcut(cancelShortcut)
                        .focusable(interactions: danger ? .edit : .activate)
                        .focused($cancelFocused)
                        .initialDialogFocus { if danger { cancelFocused = true } }
                }
                Button(role: danger ? .destructive : nil, action: confirm) {
                    if busy { Spinner() }
                    Text(verbatim: action)
                }
                .disabled(busy || !enabled)
                .buttonStyle(RokanButtonStyle(kind: danger ? .danger : .primary))
                .accessibilityIdentifier("\(identifier)-confirm")
                .keyboardShortcut(confirmShortcut)
                .rokanTooltip(actionHelp ?? "")
            }
            .padding(.top, theme.spacing(4))
        }
        .padding(theme.spacing(4))
        .frame(width: CGFloat(width.rawValue) * theme.spacing(6))
        .fixedSize(horizontal: false, vertical: true)
        .floating()
        .defaultFocus($cancelFocused, danger, priority: .userInitiated)
        .onExitCommand(perform: cancel)
    }

    private var content: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: 0) {
            Text(description)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary))
                .frame(minHeight: CGFloat(theme.metrics.h20))
            if let detail { detail.padding(.top, theme.spacing(2)) }
        }
    }
}

private struct OptionLine: View {
    @Bindable var option: ConfirmationOption
    let identifier: String
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Checkbox(isOn: $option.on, label: option.label, identifier: identifier).fixedSize()
            Text(option.note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct FormDialog<Fields: View, Actions: View>: View {
    enum Width {
        case compact, small, standard, configuration, medium, large, benchmark, results, comparison, reader
    }

    let title: String
    var subtitle: String?
    let close: (@MainActor () -> Void)?
    var width: Width = .small
    var maxWidth = CGFloat.infinity
    var height: CGFloat?
    var escape = true
    var windowHeight: CGFloat?
    @ViewBuilder let fields: () -> Fields
    @ViewBuilder let actions: () -> Actions
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let size: CGFloat = switch width {
        case .benchmark: 26 * theme.spacing(4)
        case .results: 32 * theme.spacing(4)
        case .comparison: 44 * theme.spacing(4)
        case .compact: 14 * theme.spacing(6)
        case .small: 560 * CGFloat(theme.metrics.scale)
        case .standard: CGFloat(theme.metrics.sheetWidth)
        case .configuration: 684 * CGFloat(theme.metrics.h32) / 32
        case .medium: 24 * theme.spacing(6)
        case .large: 30 * theme.spacing(6)
        case .reader: 28 * theme.spacing(6)
        }
        VStack(alignment: .leading, spacing: 0) {
            SheetHeader(title: title, subtitle: subtitle, closeIdentifier: "dialog-close", canClose: close != nil) {
                close?()
            } accessory: {
                EmptyView()
            }
            Group {
                if let windowHeight {
                    let frame = CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight) + 2 * theme.spacing(3)
                    FittedScroll(height: windowHeight - 2 * theme.spacing(3) - frame) { content }
                } else {
                    content
                }
            }
            .frame(maxWidth: .infinity, maxHeight: height == nil ? nil : .infinity, alignment: .topLeading)
            .padding(.top, theme.spacing(3))
            .padding(.bottom, theme.spacing(height == nil ? 3 : 2))
            .overlay(alignment: .top) {
                theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator))
            }
            .overlay(alignment: .bottom) {
                theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator))
            }
            .padding(.horizontal, theme.spacing(4))
            HStack(spacing: theme.spacing(1), content: actions)
                .frame(maxWidth: .infinity, alignment: .trailing)
                .frame(height: CGFloat(theme.metrics.editorFooterHeight))
                .padding(.horizontal, theme.spacing(4))
        }
        .frame(width: min(size, maxWidth), height: height)
        .floating()
        .cancelsOnEscape(escape ? close : nil)
    }

    private var content: some View {
        VStack(alignment: .leading, spacing: settings.theme.spacing(3), content: fields)
    }
}

public struct DialogConfirmer: Confirmer {
    private let settings: SettingsStore
    private let window: @MainActor @Sendable () -> NSWindow?

    public init(settings: SettingsStore, window: @escaping @MainActor @Sendable () -> NSWindow?) {
        self.settings = settings
        self.window = window
    }

    @MainActor static func detail(_ confirmation: Confirmation, theme: Theme) -> AnyView? {
        if !confirmation.grants.isEmpty { return AnyView(SecretGrantList(grants: confirmation.grants)) }
        if confirmation.warning == nil && confirmation.stopsTitle == nil && confirmation.keepsTitle == nil && confirmation.option == nil { return nil }
        return AnyView(VStack(alignment: .leading, spacing: theme.spacing(2)) {
            if let warning = confirmation.warning {
                Label(warning, icon: .warning)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.textAlert))
                    .accessibilityIdentifier("\(confirmation.identifier)-warning")
            }
            if let title = confirmation.stopsTitle { ForwardLines(title: title, lines: confirmation.stops, identifier: "stopped-forwards") }
            if let title = confirmation.keepsTitle { ForwardLines(title: title, lines: confirmation.keeps, identifier: "kept-forwards") }
            if let option = confirmation.option { OptionLine(option: option, identifier: "\(confirmation.identifier)-option") }
        })
    }

    @MainActor public func ask(_ confirmation: Confirmation) async -> Answer {
        guard let window = window() else { return .cancel }
        let parent = window.topmostSheet
        let sheet = NSPanel(contentRect: .zero, styleMask: [.titled, .fullSizeContentView], backing: .buffered, defer: false)
        sheet.titleVisibility = .hidden
        sheet.titlebarAppearsTransparent = true
        sheet.isOpaque = false
        sheet.backgroundColor = .clear
        let dialog = ConfirmDialog(
            title: confirmation.title, description: confirmation.message, action: confirmation.action, danger: confirmation.danger,
            identifier: confirmation.identifier, cancelTitle: confirmation.cancel,
            detail: Self.detail(confirmation, theme: settings.theme), windowHeight: window.contentLayoutRect.height,
            alternativeKind: confirmation.danger ? .text : .danger,
            alternative: confirmation.other.map { title in
                (title, { [weak sheet] in if let sheet { parent.endSheet(sheet, returnCode: .alertSecondButtonReturn) } })
            },
            cancel: { [weak sheet] in if let sheet { parent.endSheet(sheet, returnCode: .cancel) } },
            confirm: { [weak sheet] in if let sheet { parent.endSheet(sheet, returnCode: .alertFirstButtonReturn) } }
        )
        let state = WindowState()
        state.watchMotion(of: sheet)
        let host = NSHostingView(rootView: dialog.modifier(MotionSetting()).focusRings().environment(settings).environment(state))
        sheet.contentView = host
        sheet.setContentSize(host.fittingSize)
        let response = await ModalSheets.run(sheet) { await parent.beginSheet(sheet) }
        return switch response {
        case .alertFirstButtonReturn: .action
        case .alertSecondButtonReturn: .other
        default: .cancel
        }
    }
}
