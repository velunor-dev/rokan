// Authentication queue front. The presenter reuses one sheet, so key fields and answers by prompt ID and let
// Rust reject stale clicks. Identify the actual hop and honor each challenge's echo flag. Consume secret buffers
// on submission and clear them on cancellation or dismissal. Empty answers differ from cancellation.
//
// Return leaves host-key prompts pending and cancels destructive sudo prompts. Keep answer controls
// reachable even when a server supplies a long challenge.
import RokanCore
import RokanKit
import SwiftUI

@MainActor final class PromptForm {
    struct Field: Equatable {
        let label: String
        let secure: Bool
    }

    let prompt: RokanCore.PromptView
    let password = SecretBuffer()
    let answers: [SecretBuffer]

    init(prompt: RokanCore.PromptView) {
        self.prompt = prompt
        answers = Self.fields(prompt).map { _ in SecretBuffer() }
    }

    private static func fields(_ prompt: RokanCore.PromptView) -> [Field] {
        guard case .keyboard(_, _, let fields) = prompt.kind else { return [] }
        return fields.map { Field(label: $0.label, secure: !$0.echo) }
    }

    var fields: [Field] { Self.fields(prompt) }

    var isHostKey: Bool {
        if case .hostKey = prompt.kind { true } else { false }
    }

    var sudo: SudoAction? {
        if case .sudo(_, let action, _) = prompt.kind { action } else { nil }
    }

    var destructive: Bool { sudo == .uninstall }
    var cancelByDefault: Bool { isHostKey || destructive }

    var passwordLabel: String? {
        switch prompt.kind {
        case .sudo: "ui-prompt-sudo-password"
        case .password: "ui-auth-password"
        case .keyboard, .hostKey: nil
        }
    }

    var retryError: String? {
        if case .sudo(_, _, true) = prompt.kind { L("prompt-sudo-wrong") } else { nil }
    }

    var title: String {
        switch prompt.kind {
        case .hostKey: L("ui-prompt-hostkey-title")
        case .sudo: L("prompt-sudo-title")
        case .password: L("ui-prompt-password-title")
        case .keyboard(let title, _, _): title.isEmpty ? L("ui-prompt-auth-title") : title
        }
    }

    var subtitle: String { prompt.name }

    var instructions: String {
        switch prompt.kind {
        case .keyboard(_, let instructions, _): return instructions
        case .sudo(let user, let action, _):
            let key = switch action {
            case .install: "prompt-sudo-install"
            case .authorize: "prompt-sudo-authorize"
            case .uninstall: "prompt-sudo-uninstall"
            }
            return L(key, ["user": user, "host": prompt.name])
        case .hostKey: return L("ui-prompt-hostkey-note", ["name": prompt.name])
        case .password: return ""
        }
    }

    func submit(_ store: PromptsStore) {
        defer { clear() }
        switch prompt.kind {
        case .hostKey: store.answerHostKey(id: prompt.id, accept: true)
        case .password, .sudo: store.answerPassword(id: prompt.id, password: password.take() ?? "")
        case .keyboard: store.answerKeyboard(id: prompt.id, answers: answers.map { $0.take() ?? "" })
        }
    }

    func cancel(_ store: PromptsStore) {
        defer { clear() }
        switch prompt.kind {
        case .hostKey: store.answerHostKey(id: prompt.id, accept: false)
        case .password, .sudo: store.answerPassword(id: prompt.id, password: nil)
        case .keyboard: store.answerKeyboard(id: prompt.id, answers: nil)
        }
    }

    func clear() {
        password.clear()
        answers.forEach { $0.clear() }
    }
}

public struct PromptView: View {
    private let store: PromptsStore
    private let maxHeight: CGFloat

    public init(store: PromptsStore, maxHeight: CGFloat) {
        self.store = store
        self.maxHeight = maxHeight
    }

    static func more(_ snapshot: PromptsSnapshot) -> String? {
        let waiting = snapshot.pending.count - 1
        return waiting > 0 ? labelCount(id: "ui-prompt-more-n", n: UInt32(waiting)) : nil
    }

    public var body: some View {
        Group {
            if let prompt = store.snapshot.pending.first {
                PromptBody(prompt: prompt, store: store, more: Self.more(store.snapshot), maxHeight: maxHeight)
                    .id(prompt.id)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-prompt")
        .dropdownHost()
    }
}

struct PromptBody: View {
    let store: PromptsStore
    let more: String?
    let maxHeight: CGFloat
    @State private var form: PromptForm
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @Environment(SettingsStore.self) private var settings

    init(prompt: RokanCore.PromptView, store: PromptsStore, more: String?, maxHeight: CGFloat) {
        self.store = store
        self.more = more
        self.maxHeight = maxHeight
        _form = State(initialValue: PromptForm(prompt: prompt))
    }

    var body: some View {
        let theme = settings.theme
        Group {
            if form.sudo != nil {
                FormDialog(title: form.title, close: { form.cancel(store) }, width: .compact) {
                    let chrome = CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight) + theme.spacing(3) + theme.spacing(4)
                    fields(height: maxHeight - chrome, padding: 0)
                        .padding(.bottom, theme.spacing(0))
                } actions: {
                    footer
                }
            } else {
                VStack(alignment: .leading, spacing: 0) {
                    fields(height: maxHeight - footerHeight, padding: theme.spacing(4))
                    footer
                        .padding([.horizontal, .bottom], theme.spacing(4))
                        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
                }
                .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
                .floating()
                .cancelsOnEscape { form.cancel(store) }
            }
        }
        .onDisappear { form.clear() }
    }

    private func fields(height: CGFloat, padding: CGFloat) -> some View {
        ScrollView {
            content
                .padding(padding)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                .overlayScrollers()
        }
        .frame(height: max(min(contentHeight, height), 0))
    }

    private var content: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(form.sudo == nil ? 4 : 2)) {
            if form.sudo == nil {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    Text(form.title)
                        .font(Font(theme.font(.dialogTitle)))
                        .foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("prompt-title")
                    if !form.isHostKey {
                        Text(form.subtitle)
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.textSecondary))
                            .accessibilityIdentifier("prompt-name")
                    }
                }
            }
            if !form.instructions.isEmpty {
                Text(form.instructions)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .fixedSize(horizontal: false, vertical: true)
            }
            if case .hostKey(let host, let port, let algorithm, let fingerprint) = form.prompt.kind {
                FingerprintField(label: L("ui-login-address"), value: "\(host):\(port)", identifier: "prompt-ui-editor-host")
                FingerprintField(label: FingerprintField.title("ui-hostkey-fingerprint", algorithm), value: fingerprint,
                                 identifier: "prompt-ui-hostkey-fingerprint")
            } else if case .password(let user) = form.prompt.kind {
                HStack(alignment: .firstTextBaseline, spacing: theme.spacing(3)) {
                    Text(L("ui-editor-user")).foregroundStyle(theme.color(.textSecondary))
                    Text(user)
                        .foregroundStyle(theme.color(.text))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                        .accessibilityIdentifier("prompt-ui-editor-user")
                }
                .font(Font(theme.font(.body)))
            }
            if let label = form.passwordLabel {
                TextInput(
                    label, text: Bindable(form.password).value, identifier: "prompt-password", secure: true,
                    error: form.retryError, placeholder: form.sudo == nil ? "" : L(label), focusOnAppear: true
                )
                if form.sudo != nil {
                    Text(L("prompt-sudo-note"))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                }
            }
            ForEach(Array(form.fields.enumerated()), id: \.offset) { index, field in
                TextInput(
                    label: field.label, text: Bindable(form.answers[index]).value, identifier: "prompt-field-\(index)",
                    secure: field.secure, focusOnAppear: index == 0
                )
            }
            if let error = store.error {
                ErrorText(text: error)
                    .accessibilityIdentifier("prompt-error")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var footer: some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(form.sudo == nil ? 2 : 1)) {
            if form.isHostKey {
                Text(L("ui-prompt-hostkey-save"))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
            }
            if let more {
                Text(more)
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textSecondary))
                    .accessibilityIdentifier("prompt-more")
            }
            Spacer()
            Button(L("ui-cancel")) { form.cancel(store) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .focusRing(form.cancelByDefault, theme: theme, radius: CGFloat(theme.metrics.radius))
                .keyboardShortcut(form.destructive ? .defaultAction : nil)
                .accessibilityIdentifier("prompt-cancel")
            if form.isHostKey {
                Button(L("ui-prompt-trust")) { form.submit(store) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .accessibilityIdentifier("prompt-trust")
            } else {
                let submit = switch form.sudo {
                case .install: "ui-agent-install"
                case .authorize: "ui-agent-authorize"
                case .uninstall: "monitor-agent-uninstall-action"
                case nil: "ui-prompt-submit"
                }
                Button(L(submit), role: form.destructive ? .destructive : nil) { form.submit(store) }
                    .keyboardShortcut(form.destructive ? nil : .defaultAction)
                    .buttonStyle(RokanButtonStyle(kind: form.destructive ? .danger : .primary))
                    .accessibilityIdentifier("prompt-submit")
            }
        }
        .font(Font(theme.font(.body)))
    }
}

struct FingerprintField: View {
    let label: String
    let value: String
    let identifier: String
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var pasteboard

    static func title(_ id: String, _ algorithm: String) -> String {
        let name = algorithm.hasPrefix("ssh-") ? String(algorithm.dropFirst(4)) : algorithm
        return "\(L(id)) · \(name.uppercased())"
    }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(label).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            HStack {
                Text(verbatim: value)
                    .font(Font(theme.font(.mono)))
                    .foregroundStyle(theme.color(.text))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .accessibilityIdentifier(identifier)
                IconButton(icon: .copy, labelID: "ui-menu-copy", identifier: "\(identifier)-copy") { pasteboard.copy(value) }
                    .accessibilityLabel("\(L("ui-menu-copy")) \(label)")
            }
            .padding(theme.spacing(2))
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
        }
    }
}
