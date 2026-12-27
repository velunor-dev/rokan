// Secure fields bind to a SecretBuffer. Return and focus loss both commit pending editor changes.
// A secret that can be revealed swaps the secure field for a plain one over the same text. The swap is neither a loss
// of focus nor a commit and puts the caret at the end. The plain field is an NSTextField because SwiftUI's
// accessibility modifiers leave the selection and the text ranges of its own field readable, and AppKit reads a cell
// both through the current protocol and through the older attribute calls.
// An accessory is a small button inside the field, behind the text.
// Keep the error's identifier as a scroll target. Server prompts supply a rendered label instead of a Fluent ID.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct TextInput: View {
    private let label: String
    private let showsLabel: Bool
    private let showsError: Bool
    @Binding private var text: String
    private let identifier: String
    private let secure: Bool
    private let reveals: Bool
    private let mono: Bool
    private let error: String?
    private let hint: String
    @Environment(\.controlActiveState) private var activeState
    private let placeholder: String
    private let icon: Icon?
    #if canImport(RokanMock)
    @Environment(\.forcedState) private var forcedState
    #endif
    private let focusOnAppear: Bool
    private let compact: Bool
    private let accessory: AnyView?
    private let commit: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @FocusState private var focused: Bool
    @State private var revealed = false
    @State private var swapping = false
    @State private var caret = 0

    init(
        _ labelID: String, text: Binding<String>, identifier: String, secure: Bool = false, reveals: Bool = false, mono: Bool = false,
        error: String? = nil, placeholder: String = "", icon: Icon? = nil, focusOnAppear: Bool = false,
        showsLabel: Bool = true, showsError: Bool = true, compact: Bool = false, accessory: AnyView? = nil,
        commit: @escaping @MainActor () -> Void = {}
    ) {
        self.init(
            label: L(labelID), text: text, identifier: identifier, secure: secure, reveals: reveals, mono: mono, error: error, placeholder: placeholder, icon: icon,
            focusOnAppear: focusOnAppear, showsLabel: showsLabel, showsError: showsError, compact: compact,
            accessory: accessory, commit: commit
        )
    }

    init(
        label: String, hint: String = "", text: Binding<String>, identifier: String, secure: Bool = false, reveals: Bool = false, mono: Bool = false,
        error: String? = nil, placeholder: String = "", icon: Icon? = nil, focusOnAppear: Bool = false,
        showsLabel: Bool = true, showsError: Bool = true, compact: Bool = false, accessory: AnyView? = nil,
        commit: @escaping @MainActor () -> Void = {}
    ) {
        self.label = label
        self.hint = hint
        self.showsLabel = showsLabel
        self.showsError = showsError
        _text = text
        self.identifier = identifier
        self.secure = secure || reveals
        self.reveals = reveals
        self.mono = mono
        self.error = error
        self.placeholder = placeholder
        self.icon = icon
        self.focusOnAppear = focusOnAppear
        self.compact = compact
        self.accessory = accessory
        self.commit = commit
    }

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.radius)
        let shape = RoundedRectangle(cornerRadius: radius)
        let invalid = error?.isEmpty == false
        let ringed = focused && FocusVisible.shared.shown
        #if canImport(RokanMock)
        let active = forcedState.map { $0 == .focused } ?? ringed
        #else
        let active = ringed
        #endif
        let line = CGFloat(theme.metrics.separator)
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            if showsLabel {
                Text(label)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityHidden(true)
            }
            field
                .labelsHidden()
                .textFieldStyle(.plain)
                .font(Font(theme.font(mono ? .mono : compact ? .small : .body)))
                .foregroundStyle(theme.color(.text))
                .focused($focused)
                .onSubmit(commit)
                .onChange(of: activeState) { if activeState == .inactive { revealed = false } }
                .onDisappear { revealed = false }
                .onChange(of: focused) { _, now in
                    if swapping {
                        if now { caret += 1 } else { focused = true }
                        swapping = !now
                    } else if !now { commit() }
                }
                .task(id: focusOnAppear) {
                    if focusOnAppear { focused = true }
                }
                .accessibilityLabel(label)
                .accessibilityHint(error ?? hint)
                .accessibilityIdentifier(identifier)
                .background { if reveals { CaretAtEnd(turn: caret).accessibilityHidden(true) } }
                .padding(.leading, icon == nil ? 0 : CGFloat(theme.metrics.iconSmall) + theme.spacing(1))
                .overlay(alignment: .leading) {
                    if let icon {
                        Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall))
                            .foregroundStyle(theme.color(.icon)).accessibilityHidden(true).allowsHitTesting(false)
                    }
                }
                .modifier(Reveal(shown: reveals ? revealed : nil, identifier: identifier, toggle: reveal))
                .modifier(Accessory(view: accessory))
                .padding(.horizontal, theme.spacing(1))
                .frame(height: CGFloat(compact ? theme.metrics.h24 : theme.metrics.h32))
                .background {
                    shape.fill(theme.color(.field).shadow(.inner(
                        color: theme.color(.terminal).opacity(invalid ? 0.35 : 0.24),
                        radius: invalid ? line : CGFloat(theme.metrics.radiusBar), y: line
                    )))
                }
                .overlay {
                    shape.strokeBorder(theme.color(invalid ? .statusWarn : active ? .statusInfo : .separator),
                                       lineWidth: active || invalid ? CGFloat(theme.metrics.accentLine) : line / displayScale)
                        .allowsHitTesting(false)
                }
            if showsError, let error, !error.isEmpty {
                ErrorText(text: error, role: .small)
                    .accessibilityIdentifier("\(identifier)-error")
                    .id("\(identifier)-error")
            }
        }
    }

    @ViewBuilder private var field: some View {
        let prompt = Text(placeholder).foregroundStyle(settings.theme.color(.textTertiary))
        if secure && !revealed {
            SecureField(label, text: $text, prompt: prompt)
        } else if secure {
            RevealedField(text: $text, placeholder: placeholder, mono: mono, theme: settings.theme, commit: commit)
        } else {
            TextField(label, text: $text, prompt: prompt)
        }
    }

    private func reveal() {
        swapping = focused
        revealed.toggle()
    }
}

private struct Reveal: ViewModifier {
    let shown: Bool?
    let identifier: String
    let toggle: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        if let shown {
            HStack(spacing: settings.theme.spacing(0)) {
                content
                Button(shown ? SecretLabels.hide : SecretLabels.show, action: toggle)
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).fixedSize()
                    .accessibilityIdentifier("\(identifier)-reveal")
                    .padding(.trailing, -settings.theme.spacing(0))
            }
        } else {
            content
        }
    }
}

private struct Accessory: ViewModifier {
    let view: AnyView?
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        HStack(spacing: settings.theme.spacing(0)) {
            content
            if let view { view.fixedSize().padding(.trailing, -settings.theme.spacing(0)) }
        }
    }
}

private struct CaretAtEnd: NSViewRepresentable {
    let turn: Int

    @MainActor final class Coordinator { var turn = 0 }

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> NSView { NSView() }

    func updateNSView(_ view: NSView, context: Context) {
        guard turn != context.coordinator.turn else { return }
        context.coordinator.turn = turn
        (view.window?.firstResponder as? NSTextView)?.moveToEndOfDocument(nil)
    }
}

private struct RevealedField: NSViewRepresentable {
    @Binding var text: String
    let placeholder: String
    let mono: Bool
    let theme: Theme
    let commit: @MainActor () -> Void

    final class Cell: NSTextFieldCell {
        override func accessibilityValue() -> Any? { "" }
        override func accessibilitySelectedText() -> String? { nil }
        override func accessibilityString(for range: NSRange) -> String? { nil }
        override func accessibilityAttributedString(for range: NSRange) -> NSAttributedString? { nil }
        override func accessibilityRTF(for range: NSRange) -> Data? { nil }
        override func accessibilityNumberOfCharacters() -> Int { 0 }
        override func accessibilityAttributeValue(_ attribute: NSAccessibility.ParameterizedAttribute, forParameter parameter: Any?) -> Any? { nil }

        @available(macOS, deprecated: 10.10)
        override func accessibilityAttributeValue(_ attribute: NSAccessibility.Attribute) -> Any? {
            switch attribute {
            case .value: ""
            case .selectedText: nil
            case .numberOfCharacters: 0
            default: super.accessibilityAttributeValue(attribute)
            }
        }
    }

    final class Field: NSTextField {
        override class var cellClass: AnyClass? {
            get { Cell.self }
            set {}
        }
    }

    @MainActor final class Coordinator: NSObject, NSTextFieldDelegate {
        var change: (String) -> Void = { _ in }
        var commit: @MainActor () -> Void = {}

        func controlTextDidChange(_ notification: Notification) {
            if let field = notification.object as? NSTextField { change(field.stringValue) }
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            if selector == #selector(NSResponder.insertNewline) { commit() }
            return false
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeNSView(context: Context) -> Field {
        let field = Field()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = true
        field.cell?.isScrollable = true
        field.delegate = context.coordinator
        return field
    }

    func updateNSView(_ field: Field, context: Context) {
        context.coordinator.change = { text = $0 }
        context.coordinator.commit = commit
        let font = theme.font(mono ? .mono : .body)
        field.isEnabled = context.environment.isEnabled
        field.font = font
        field.textColor = theme.nsColor(.text)
        field.placeholderAttributedString = NSAttributedString(string: placeholder, attributes: [
            .font: font, .foregroundColor: theme.nsColor(.textTertiary),
        ])
        if field.stringValue != text { field.stringValue = text }
    }
}
