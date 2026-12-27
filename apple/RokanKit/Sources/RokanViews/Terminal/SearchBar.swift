// Terminal search for the focused pane. Clear the view that actually ran the search. Dismissing on a pane
// change must not redirect focus, unlike explicit close. Read Shift from the field editor's event because
// NSApp.currentEvent need not be that key. Keep composition commands with the input method and leave global
// key equivalents to the menu while the field has focus.
import AppKit
import Observation
import RokanKit
import RokanTerminal
import SwiftUI

@MainActor @Observable public final class TerminalSearch {
    public private(set) var isOpen = false
    private(set) var requests = 0
    private(set) var problem: String?
    private(set) var position: String?
    @ObservationIgnored private weak var target: TerminalView?

    public init() {}

    public func open() {
        isOpen = true
        requests += 1
    }

    func update(_ pattern: String, in view: TerminalView) {
        target = view
        position = nil
        problem = view.search(pattern) ? nil : "ui-search-invalid"
    }

    func next(forward: Bool, in view: TerminalView) {
        target = view
        guard problem != "ui-search-invalid" else { return }
        problem = view.searchNext(forward: forward) ? nil : "ui-search-no-match"
        position = view.searchPosition.map { "\($0.index) / \($0.total)" }
    }

    func close(_ view: TerminalView) {
        dismiss()
        view.window?.makeFirstResponder(view)
    }

    func dismiss() {
        guard isOpen else { return }
        target?.searchClear()
        target = nil
        position = nil
        problem = nil
        isOpen = false
    }
}

struct SearchBar: View {
    let search: TerminalSearch
    let view: TerminalView
    @Environment(SettingsStore.self) private var settings
    @State private var focused = false

    var body: some View {
        let theme = settings.theme
        let ringed = focused && FocusVisible.shared.shown
        HStack(spacing: theme.spacing(2)) {
            HStack(spacing: theme.spacing(1)) {
                Image(icon: .magnifyingGlass).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                SearchField(search: search, view: view, request: search.requests, placeholder: L("ui-search-placeholder"), font: theme.font(.body), focused: $focused)
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(maxWidth: CGFloat(theme.metrics.h32) * 8, minHeight: CGFloat(theme.metrics.h28))
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            .overlay {
                RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                    .strokeBorder(theme.color(search.problem != nil ? .statusAlert : ringed ? .statusInfo : .border), lineWidth: CGFloat(theme.metrics.separator))
            }
            if let problem = search.problem {
                ErrorText(text: L(problem))
                    .lineLimit(1)
            } else if let position = search.position {
                Text(position).numeric().foregroundStyle(theme.color(.textSecondary)).fixedSize()
            }
            IconButton(icon: .caretUp, labelID: "ui-search-previous", identifier: "search-previous") {
                search.next(forward: false, in: view)
            }
            IconButton(icon: .caretDown, labelID: "ui-search-next", identifier: "search-next") {
                search.next(forward: true, in: view)
            }
            Spacer(minLength: 0)
            IconButton(labelID: "ui-close-search", identifier: "search-close") {
                search.close(view)
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h36))
        .background(theme.color(.panel))
    }
}

private struct SearchField: NSViewRepresentable {
    let search: TerminalSearch
    let view: TerminalView
    let request: Int
    let placeholder: String
    let font: NSFont
    @Binding var focused: Bool

    func makeCoordinator() -> Coordinator {
        Coordinator(search: search, view: view)
    }

    func makeNSView(context: Context) -> FocusingField {
        let field = SearchTextField()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.delegate = context.coordinator
        field.setAccessibilityIdentifier("search-field")
        field.editing = { focused = $0 }
        return field
    }

    func updateNSView(_ field: FocusingField, context: Context) {
        let coordinator = context.coordinator
        coordinator.search = search
        coordinator.view = view
        field.placeholderString = placeholder
        field.font = font
        guard coordinator.request != request else { return }
        coordinator.request = request
        field.claim()
    }

    @MainActor final class Coordinator: NSObject, NSTextFieldDelegate {
        var search: TerminalSearch
        var view: TerminalView
        var request = 0

        init(search: TerminalSearch, view: TerminalView) {
            self.search = search
            self.view = view
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField else { return }
            search.update(field.stringValue, in: view)
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            switch selector {
            case #selector(NSResponder.insertNewline(_:)):
                search.next(forward: (textView as? SearchEditor)?.shift != true, in: view)
            case #selector(NSResponder.cancelOperation(_:)):
                search.close(view)
            default:
                return false
            }
            return true
        }
    }
}

private final class SearchEditor: NSTextView {
    private(set) var shift = false

    override func keyDown(with event: NSEvent) {
        shift = event.modifierFlags.contains(.shift)
        super.keyDown(with: event)
    }
}

private final class SearchFieldCell: NSTextFieldCell {
    private let editor: SearchEditor = {
        let editor = SearchEditor()
        editor.isFieldEditor = true
        return editor
    }()

    override func fieldEditor(for controlView: NSView) -> NSTextView? {
        editor
    }
}

private final class SearchTextField: FocusingField {
    override class var cellClass: AnyClass? {
        get { SearchFieldCell.self }
        set {}
    }
}

class FocusingField: NSTextField {
    var editing: (@MainActor (Bool) -> Void)?
    private var pending = false

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()
        if became { editing?(true) }
        return became
    }

    override func textDidEndEditing(_ notification: Notification) {
        super.textDidEndEditing(notification)
        editing?(false)
    }

    func claim() {
        pending = true
        focusIfPending()
    }

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        focusIfPending()
    }

    private func focusIfPending() {
        guard pending, let window else { return }
        pending = false
        window.makeFirstResponder(self)
    }
}
