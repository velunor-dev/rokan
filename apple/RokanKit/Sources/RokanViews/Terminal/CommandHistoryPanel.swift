// Command history panel. A pick fills the command bar without executing anything. Keep confirmed clearing
// available even for unreadable history because clearing does not require decryption.
import RokanCore
import RokanKit
import SwiftUI

struct CommandHistoryPanel: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(CommandsStore.self) private var commands
    @Environment(\.confirmer) private var confirmer
    @State private var hovering: String?
    @State private var busy: Set<String> = []
    @State private var errors: [String: String] = [:]

    static func showsClear(_ snapshot: CommandsSnapshot) -> Bool {
        !snapshot.entries.isEmpty || snapshot.error != nil
    }

    var body: some View {
        let theme = settings.theme
        let snapshot = commands.snapshot
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            if let error = snapshot.error {
                ErrorText(text: error)
                    .accessibilityIdentifier("command-history-error")
            }
            if Self.showsClear(snapshot) {
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(snapshot.entries, id: \.id) { row($0) }
                    }
                    .overlayScrollers()
                }
                ActionButton(
                    "ui-command-history-clear", icon: .trash, identifier: "command-history-clear", role: .destructive,
                    busy: busy.contains("command-history-clear"), error: errors["command-history-clear"]
                ) {
                    clear()
                }
            } else {
                Text(L("ui-command-history-empty"))
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.textTertiary))
            }
        }
        .padding(theme.spacing(3))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
    }

    private func row(_ entry: CommandEntry) -> some View {
        let theme = settings.theme
        let delete = "command-history-delete-\(entry.id)"
        let remove: @MainActor () -> Void = { perform(delete) { await commands.delete(id: entry.id).message } }
        return HStack(spacing: theme.spacing(2)) {
            Button {
                Task { await window.fillCommandBar(entry.line, settings: settings) }
            } label: {
                Text(entry.line)
                    .font(Font(theme.font(.mono)))
                    .foregroundStyle(theme.color(.text))
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .rokanTooltip(entry.line, when: .truncated)
            .accessibilityIdentifier("command-history-row-\(entry.id)")
            ActionButton(
                "ui-delete", icon: .trash, identifier: delete, role: .destructive, busy: busy.contains(delete), error: errors[delete]
            ) { remove() }
            .rowActions(hovering == entry.id || busy.contains(delete) || errors[delete] != nil)
        }
        .frame(minHeight: CGFloat(theme.metrics.h28))
        .contentShape(Rectangle())
        .onHover { hovering = $0 ? entry.id : nil }
        .rokanContextMenu(entry.line) {
            MenuEntry(title: L("ui-delete"), icon: .trash, enabled: !busy.contains(delete), danger: true, action: remove)
        }
        .accessibilityAction(named: Text(L("ui-delete")), remove)
    }

    private func clear() {
        let confirmation = Confirmation(
            title: L("ui-command-history-clear"), message: L("ui-command-history-clear-confirm"), action: L("ui-delete"),
            cancel: L("ui-cancel"), identifier: "confirm-clear-command-history"
        )
        Task {
            guard await confirmer.confirm(confirmation) else { return }
            perform("command-history-clear") { await commands.clear().message }
        }
    }

    private func perform(_ key: String, _ action: @escaping @MainActor () async -> String?) {
        busy.insert(key)
        errors[key] = nil
        Task {
            errors[key] = await action()
            busy.remove(key)
        }
    }
}
