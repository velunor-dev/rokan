// The model can republish the ticket while a submission runs. Only its busy state and refusal
// affect the open controls. The draft retains the original field layout and the user's edits.
import RokanCore
import RokanKit
import SwiftUI

struct PluginFormView: View {
    let form: PluginForm
    let draft: PluginDraft
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @FocusState private var cancelFocused: Bool
    @State private var height: CGFloat?
    @State private var noticeHeight: CGFloat = 0
    private var theme: Theme { settings.theme }

    private func cancel() { store.closePluginDialog(.action(form: form)) }
    private func submit() { store.submitPluginForm(draft) }

    var body: some View {
        Group {
            if draft.fields.isEmpty {
                ConfirmDialog(title: form.title, description: form.message ?? "", action: form.confirm, danger: form.danger,
                              identifier: "plugin-form", busy: form.busy, detail: form.issue.map { AnyView(refusal($0)) },
                              cancel: cancel, confirm: submit)
            } else {
                editor
            }
        }
        .onChange(of: form.issue) {
            if let issue = form.issue { AccessibilityNotification.Announcement(issue.message).post() }
        }
    }

    private var editor: some View {
        let fields = draft.fields.filter(\.visible)
        let warning = form.danger ? form.message : nil
        let limit = window.size.height - CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight) - 6 * theme.spacing(4) - noticeHeight
        return FormDialog(title: form.title, close: cancel) {
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(3)) {
                    ForEach(fields.indices, id: \.self) { i in
                        if !fields[i].beside {
                            HStack(alignment: .top, spacing: theme.spacing(2)) {
                                field(fields[i], first: i == 0)
                                if i + 1 < fields.count, fields[i + 1].beside {
                                    field(fields[i + 1], first: false).frame(width: 2 * CGFloat(theme.metrics.h56))
                                }
                            }
                            .disabled(form.busy)
                        }
                    }
                    if !form.danger, let message = form.message {
                        Text(verbatim: message).fixedSize(horizontal: false, vertical: true)
                            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlayScrollers()
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            }
            .frame(height: min(height ?? limit, limit))
            if warning != nil || form.issue != nil {
                VStack(alignment: .leading, spacing: theme.spacing(3)) {
                    if let warning {
                        HStack(alignment: .top, spacing: theme.spacing(1)) {
                            Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                            Text(verbatim: warning).fixedSize(horizontal: false, vertical: true)
                        }
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.statusWarn))
                    }
                    if let issue = form.issue { refusal(issue) }
                }
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { noticeHeight = $0 + theme.spacing(3) }
                .onDisappear { noticeHeight = 0 }
            }
        } actions: {
            Button(L("ui-cancel"), role: .cancel, action: cancel)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(form.danger ? .defaultAction : nil)
                .focusable(interactions: form.danger ? .edit : .activate)
                .focused($cancelFocused)
                .onKeyPress(.space) { cancel(); return .handled }
                .accessibilityIdentifier("plugin-form-cancel")
                .padding(.trailing, form.danger ? theme.spacing(3) : 0)
            Button(role: form.danger ? .destructive : nil, action: submit) {
                HStack(spacing: theme.spacing(1)) {
                    if form.busy { Spinner() }
                    Text(verbatim: form.confirm)
                }
            }
            .buttonStyle(RokanButtonStyle(kind: form.danger ? .danger : .primary))
            .keyboardShortcut(form.danger ? nil : .defaultAction)
            .disabled(form.busy || !draft.issues.isEmpty)
            .rokanTooltip(draft.issues.first?.message ?? "")
            .accessibilityIdentifier("plugin-form-confirm")
        }
        .defaultFocus($cancelFocused, form.danger, priority: .userInitiated)
        .initialDialogFocus { if form.danger { cancelFocused = true } }
        .onSubmit { if !form.danger { submit() } }
        .dropdownHost()
    }

    private func refusal(_ issue: PluginText) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            ErrorText(text: issue.message).fixedSize(horizontal: false, vertical: true)
            if let detail = issue.detail { PanelOutput(text: detail) }
        }
    }

    private func field(_ field: PluginField, first: Bool) -> some View {
        let id = field.id
        let identifier = "plugin-field-\(id)"
        let error = draft.error(id)
        return Group {
            if field.kind == .bool || (field.kind == .choice && !field.freeText) {
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    if field.kind == .bool {
                        HStack {
                            Text(verbatim: field.label).accessibilityHidden(true)
                            Spacer(minLength: 0)
                            Toggle(field.label, isOn: Binding(get: { draft.on(id) }, set: { draft.edit(id, on: $0); draft.leave(id) }))
                                .toggleStyle(RokanToggle()).labelsHidden().accessibilityLabel(Text(verbatim: field.label))
                                .accessibilityIdentifier(identifier)
                        }
                        .frame(minHeight: CGFloat(theme.metrics.h32))
                    } else {
                        Text(verbatim: field.label).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                        let choices = field.options.map { Choice(value: $0.value, title: $0.label, identifier: "\(identifier)-\($0.value)") }
                        let selected = draft.text(id)
                        Dropdown(titleID: "plugin-view-choose", identifier: identifier, choices: choices, selected: selected, fills: true,
                                 displayTitle: choices.contains { $0.value == selected } ? nil : L("plugin-view-choose")) {
                            draft.edit(id, text: $0)
                            draft.leave(id)
                        }
                        .accessibilityLabel(Text(verbatim: field.label))
                    }
                    if let error { ErrorText(text: error, role: .small) }
                }
                .accessibilityHint(error ?? field.hint)
            } else {
                TextInput(label: field.label, hint: field.hint, text: Binding(get: { draft.text(id) }, set: { draft.edit(id, text: $0) }),
                          identifier: identifier, reveals: field.kind == .secret, mono: true, error: error,
                          focusOnAppear: first && (!form.danger || form.issue != nil) && !form.busy) {
                    draft.leave(id)
                }
            }
        }
        .disabled(!field.enabled)
    }
}
