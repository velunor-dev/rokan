import RokanCore
import RokanKit
import SwiftUI

struct QuickCommandsSection: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @State private var draft: QuickCommand?
    @State private var required = false
    @State private var error: String?
    @State private var busy = false
    @State private var hovering: String?
    @FocusState private var focused: Bool
    private var theme: Theme { settings.theme }

    var body: some View {
        let groups = settings.quickGroups
        VStack(alignment: .leading, spacing: theme.spacing(5)) {
            HStack {
                Text(L("ui-quick")).font(Font(theme.font(.dialogTitle))).accessibilityAddTraits(.isHeader)
                Spacer()
                Button(action: add) {
                    Label(L("ui-quick-add"), icon: .plus)
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("quick-new")
            }
            PanelShell(title: L("ui-quick-command"), meta: "\(groups.map(\.items.count).reduce(0, +)) · \(L("ui-quick-order"))", trailing: { Spacer() }) {
                columns(L("ui-quick-name"), L("ui-quick-command"), L("ui-editor-group"), L("ui-quick-click"))
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    .frame(height: CGFloat(theme.metrics.h24))
                QuickGroups(groups: groups, move: move, row: row)
            }
            if let draft = Binding($draft) {
                editor(draft, groups: groups)
            }
            if let error = settings.quickCommandsError ?? error { ErrorText(text: error) }
        }
        .font(Font(theme.font(.body)))
        .disabled(busy || settings.quickCommandsError != nil)
        .onAppear {
            if window.addingQuickCommand {
                window.addingQuickCommand = false
                add()
            }
        }
        #if canImport(RokanMock)
        .onAppear {
            if let id = window.previewQuickID, let item = saved(id) {
                edit(item)
                window.previewQuickID = nil
            }
        }
        #endif
    }

    private func saved(_ id: String) -> QuickCommand? {
        settings.quickGroups.lazy.flatMap(\.items).first { $0.id == id }
    }

    private func add() {
        edit(QuickCommand(id: "", name: "", command: "", group: "", click: .fill, modified: 0))
    }

    private func edit(_ item: QuickCommand?) {
        draft = item
        required = false
        error = nil
    }

    private func columns(_ name: String, _ command: String, _ group: String, _ click: String) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Text(verbatim: name).frame(width: CGFloat(theme.metrics.h48) * 3, alignment: .leading)
            Text(verbatim: command).font(Font(theme.font(.mono))).frame(maxWidth: .infinity, alignment: .leading)
            Text(verbatim: group).frame(width: CGFloat(theme.metrics.h44) * 2, alignment: .leading)
            Text(verbatim: click).frame(width: CGFloat(theme.metrics.h56) * 2, alignment: .leading)
        }
        .lineLimit(1).truncationMode(.middle)
        .padding(.leading, CGFloat(theme.metrics.h36)).padding(.trailing, CGFloat(theme.metrics.h56) + theme.spacing(2))
    }

    private func row(_ item: QuickCommand, group: String) -> some View {
        let selected = item.id == draft?.id
        return columns(item.name, item.command, group, L(item.click == .fill ? "ui-quick-fill" : "ui-quick-direct"))
            .frame(height: CGFloat(theme.metrics.h32))
            .contentShape(Rectangle()).onTapGesture { edit(item) }
            .overlay(alignment: .leading) {
                DragGrip().frame(width: CGFloat(theme.metrics.h32))
                    .focusable()
                    .modifier(MovableHeading())
                    .accessibilityLabel(item.name)
            }
            .overlay(alignment: .trailing) {
                HStack(spacing: theme.spacing(1)) {
                    IconButton(icon: .pencilSimple, labelID: "ui-menu-edit", identifier: "quick-edit-\(item.id)") { edit(item) }
                    IconButton(icon: .trash, labelID: "ui-delete", identifier: "quick-delete-\(item.id)") {
                        Task { await delete(item) }
                    }
                }
                .padding(.trailing, theme.spacing(2))
                .rowActions(selected || hovering == item.id)
            }
            .background(theme.color(selected || hovering == item.id ? .selectionRow : .panel))
            .onHover { over in hovering = over ? item.id : nil }
            .accessibilityAction(named: Text(L("ui-menu-edit"))) { edit(item) }
            .accessibilityAction(named: Text(L("ui-delete"))) { Task { await delete(item) } }
            .rokanContextMenu(item.name) {
                MenuEntry(title: L("ui-menu-edit"), icon: .pencilSimple) { edit(item) }
                MenuEntry(title: L("ui-delete"), icon: .trash, danger: true) { Task { await delete(item) } }
            }
            .rokanTooltip([item.name, item.command, group].joined(separator: "\n"), when: .truncated)
    }

    private func move(_ id: String, to target: String) {
        Task { await write { try await settings.moveQuickCommand(id: id, target: target) } }
    }

    private func editor(_ item: Binding<QuickCommand>, groups: [QuickGroup]) -> some View {
        let value = item.wrappedValue
        let new = value.id.isEmpty
        let editState = quickCommandEdit(original: saved(value.id), draft: value)
        let invalid = required && editState.missingCommand
        let title = new ? L("ui-quick-add") : L("ui-quick-edit", ["name": value.name])
        return PanelShell(title: title, trailing: { Spacer() }) {
            VStack(alignment: .leading, spacing: theme.spacing(2)) {
                HStack(alignment: .top, spacing: theme.spacing(3)) {
                    TextInput("ui-quick-name", text: item.name, identifier: "quick-name",
                              error: required && editState.missingName ? L("ui-quick-name-required") : nil, focusOnAppear: new)
                    VStack(alignment: .leading, spacing: theme.spacing(1)) {
                        HStack(alignment: .bottom, spacing: theme.spacing(1)) {
                            TextInput("ui-editor-group", text: item.group, identifier: "quick-group")
                            RokanMenu(title: L("ui-editor-group")) {
                                MenuEntry.choice(title: L("ui-group-none"), checked: value.group.isEmpty) { item.group.wrappedValue = "" }
                                for group in groups where !group.name.isEmpty {
                                    MenuEntry.choice(title: group.title, checked: group.name == value.group) { item.group.wrappedValue = group.name }
                                }
                            } label: { Image(icon: .caretDown).glyph(CGFloat(theme.metrics.iconSmall)).frame(height: CGFloat(theme.metrics.h32)) }
                            .accessibilityLabel(L("ui-editor-group"))
                        }
                        Text(L("ui-quick-group-help")).foregroundStyle(theme.color(.textSecondary))
                    }
                    .frame(width: CGFloat(theme.metrics.h44) * 5, alignment: .leading)
                }
                Text(L("ui-quick-command"))
                TextEditor(text: item.command)
                    .font(Font(theme.font(.mono))).scrollContentBackground(.hidden)
                    .frame(height: CGFloat(theme.metrics.h32) * 2)
                    .focused($focused)
                    .padding(theme.spacing(1))
                    .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                    .overlay {
                        if invalid {
                            RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                                .strokeBorder(theme.color(.statusAlert), lineWidth: CGFloat(theme.metrics.separator))
                        }
                    }
                    .focusRing(focused, theme: theme, radius: CGFloat(theme.metrics.radius))
                    .accessibilityLabel(L("ui-quick-command")).accessibilityIdentifier("quick-command")
                if invalid { ErrorText(text: L("ui-quick-command-required")) }
                Text(L("ui-quick-click"))
                SegControl(labelID: "ui-quick-click", choices: [
                    Choice(value: QuickClick.fill, title: L("ui-quick-fill"), identifier: "quick-fill"),
                    Choice(value: .execute, title: L("ui-quick-direct"), identifier: "quick-direct")
                ], selected: value.click) { item.click.wrappedValue = $0 }
                Text(L("ui-quick-help")).foregroundStyle(theme.color(.textSecondary))
                if editState.multiline {
                    Label(L("ui-quick-multiline"), icon: .warning).imageScale(.small).foregroundStyle(theme.color(.statusWarn))
                }
                HStack {
                    if !new {
                        let date = displayDate(seconds: Int64(clamping: value.modified / 1000), style: .modified)
                        Text(L("ui-quick-modified", ["date": date]))
                    }
                    Spacer()
                    Button(L("ui-cancel")) { edit(nil) }.buttonStyle(RokanButtonStyle(kind: .secondary))
                    Button(L("ui-save")) {
                        required = true
                        guard !editState.missingName, !editState.missingCommand, !editState.blocked else { return }
                        Task {
                            await write {
                                try await settings.saveQuickCommand(id: new ? nil : value.id, name: value.name, command: value.command,
                                                                    group: value.group, click: value.click)
                                edit(nil)
                            }
                        }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .secondary)).accessibilityIdentifier("quick-save")
                    .disabled(editState.blocked)
                }
                .padding(.top, theme.spacing(3))
            }
            .padding(theme.spacing(3)).font(Font(theme.font(.small)))
        }
    }

    private func delete(_ item: QuickCommand) async {
        let request = Confirmation(title: L("ui-quick-delete", ["name": item.name]), message: L("ui-quick-delete-note"),
                                   action: L("ui-delete"), cancel: L("ui-cancel"), identifier: "quick-delete")
        guard await confirmer.confirm(request) else { return }
        await write {
            try await settings.deleteQuickCommand(id: item.id)
            if draft?.id == item.id { edit(nil) }
        }
    }

    private func write(_ action: () async throws -> Void) async {
        busy = true
        defer { busy = false }
        error = nil
        do { try await action() } catch { self.error = error.message }
    }
}
