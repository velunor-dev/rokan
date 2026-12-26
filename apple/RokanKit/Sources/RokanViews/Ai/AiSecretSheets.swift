import RokanCore
import RokanKit
import SwiftUI

struct AiSecretForm: View {
    @Bindable var draft: AiSecretDraft
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }
    @State private var contentHeight: CGFloat?
    private var preview: Bool { ai.sheet == .secretPreview }

    var body: some View {
        let title = draft.id == nil ? SecretLabels.new : SecretLabels.edit
        FormDialog(title: preview ? SecretLabels.preview : title, close: ai.dismiss) {
            if let path = draft.source?.path() {
                HStack(spacing: theme.spacing(1)) {
                    Text(path).font(Font(theme.font(.mono))).lineLimit(1).truncationMode(.middle).rokanTooltip(path, when: .truncated)
                    Label(SecretLabels.plainText, icon: .warning)
                        .foregroundStyle(theme.color(.textAlert)).layoutPriority(1)
                }
            }
            if preview {
                ScrollView {
                    VStack(spacing: 0) {
                        ForEach(draft.fields) { field in ListRow(text: field.name, meta: "•••") }
                    }.overlayScrollers()
                }.frame(height: CGFloat(theme.metrics.dockMin))
            } else {
                editor
            }
            if let error = ai.error { ErrorText(text: error) }
        } actions: {
            Button(L("ui-cancel"), action: ai.dismiss).buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L(preview ? "ui-continue" : "ui-save")) {
                if preview { ai.acceptImport() }
                else { ai.saveSecret(draft) }
            }
            .keyboardShortcut(.defaultAction)
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .accessibilityIdentifier(preview ? "ai-secret-continue" : "ai-secret-save")
            .disabled(!preview && !draft.valid)
        }
        .font(Font(theme.font(.body))).foregroundStyle(theme.color(.text))
        .disabled(ai.saving)
    }

    @ViewBuilder private var editor: some View {
        let platforms: [SecretPlatform] = [.cloudflare, .aws, .spaceship, .github, .other]
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            TextInput("ui-ai-secret-name", text: $draft.name, identifier: "ai-secret-name", mono: true,
                      error: draft.name.isEmpty || draft.check.validName ? nil : L("ui-ai-secret-name-hint"), focusOnAppear: true)
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(SecretLabels.platform)
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                Dropdown(titleID: "ui-ai-secret-platform", identifier: "ai-secret-platform", choices: platforms.map {
                    Choice(value: String(describing: $0), title: $0.label, identifier: "ai-platform-\($0)", leadingIcon: $0.symbol)
                }, selected: String(describing: draft.platform), fills: true) { value in
                    if let platform = platforms.first(where: { String(describing: $0) == value }) { draft.platform = platform }
                }
            }.frame(width: CGFloat(theme.metrics.sidebarWidth))
        }
        TextInput("ui-ai-secret-note", text: $draft.note, identifier: "ai-secret-note")
        HStack {
            Text(SecretLabels.variables)
            Spacer()
            Button { draft.addField() } label: { Label(SecretLabels.addVariable, icon: .plus) }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                .accessibilityIdentifier("ai-secret-add-var")
                .disabled(!draft.check.canAdd)
        }
        let invalid = draft.check.invalid
        let hint = L("ui-ai-secret-var-hint")
        ScrollViewReader { reader in
            let limit = CGFloat(theme.metrics.dockMin)
            ScrollView {
                VStack(spacing: theme.spacing(1)) {
                    ForEach(draft.fields) { field in
                        HStack(spacing: theme.spacing(1)) {
                            TextInput("ui-ai-secret-var-name", text: Bindable(field).name, identifier: "ai-var-name-\(field.id)",
                                      mono: true, error: invalid.contains(field.name) ? hint : nil,
                                      placeholder: SecretLabels.variableName, showsLabel: false, showsError: false)
                            TextInput("ui-ai-secret-value", text: Bindable(field.value).value, identifier: "ai-var-value-\(field.id)",
                                      secure: true, mono: true, placeholder: SecretLabels.value, showsLabel: false)
                            IconButton(icon: .x, labelID: "ui-remove", identifier: "ai-var-remove-\(field.id)") {
                                draft.removeField(field)
                            }
                        }.id(field.id)
                    }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                .overlayScrollers()
            }
            .frame(height: min(contentHeight ?? limit, limit))
            .onChange(of: draft.fields.count) { old, new in
                if new > old, let last = draft.fields.last { reader.scrollTo(last.id) }
            }
        }
        Text(hint).font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(invalid.isEmpty ? .textSecondary : .textAlert))
    }
}
