// Shortcut settings and recorder. A local key monitor sees presses before menus and the focused control,
// but the system or another app can intercept them first. Cancel on loss of key window or section dismissal.
// Keep Escape available during conflict resolution. Use Shortcut.keys for the same normalization as dispatch.
//
// Check even a restored default with Rust because another action may own it. Block recording for the whole
// save so conflict checks cannot race a changing shortcut table.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class ShortcutRecorder {
    enum State: Equatable {
        case recording(refused: String?)
        case conflict(key: String, modifiers: [Modifier], actions: [ShortcutAction])
    }

    private(set) var action: ShortcutAction?
    private(set) var state = State.recording(refused: nil)
    private(set) var saving = false
    @ObservationIgnored private var monitor: Any?
    @ObservationIgnored private var settings: SettingsStore?
    @ObservationIgnored private var rows: SettingsRows?

    var recording: ShortcutAction? {
        if case .recording = state { action } else { nil }
    }

    func start(_ action: ShortcutAction, settings: SettingsStore, rows: SettingsRows) {
        guard !saving else { return }
        (self.settings, self.rows, self.action, state) = (settings, rows, action, .recording(refused: nil))
        listen()
    }

    private func listen() {
        if monitor == nil {
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                self?.handle(event) == true ? nil : event
            }
        }
    }

    func cancel() {
        action = nil
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    func handle(_ event: NSEvent) -> Bool {
        guard let action else { return false }
        let bare = event.modifierFlags.intersection([.command, .shift, .option, .control]).isEmpty
        let key = switch event.charactersIgnoringModifiers {
        case "\u{1b}": "escape"
        case "\u{7f}": "backspace"
        case "\u{F728}": "delete"
        default: ""
        }
        switch recordKey(key: key, bare: bare, conflict: recording == nil) {
        case .cancel: cancel()
        case .ignore: return false
        case .clear: save(action, key: "", modifiers: [])
        case .check:
            let pressed = Shortcut.keys(of: event)
            check(action, key: pressed.key, modifiers: pressed.modifiers)
        }
        return true
    }

    func record(_ action: ShortcutAction, key: String, modifiers: [Modifier], settings: SettingsStore, rows: SettingsRows) {
        guard !saving else { return }
        (self.settings, self.rows, self.action) = (settings, rows, action)
        listen()
        check(action, key: key, modifiers: modifiers)
    }

    func reset(_ base: Shortcut, settings: SettingsStore, rows: SettingsRows) {
        guard !saving else { return }
        (self.settings, self.rows, self.action) = (settings, rows, base.action)
        listen()
        apply(settings.checkShortcutReset(base.action), base.action, key: base.key, modifiers: base.modifiers)
    }

    func resetAll(settings: SettingsStore, rows: SettingsRows) {
        guard !saving else { return }
        cancel()
        write("shortcuts-reset", in: rows) { try await settings.resetShortcuts() }
    }

    func replace() {
        guard let action, case .conflict(let key, let modifiers, _) = state else { return }
        save(action, key: key, modifiers: modifiers)
    }

    private func check(_ action: ShortcutAction, key: String, modifiers: [Modifier]) {
        guard let settings else { return }
        apply(settings.checkShortcut(action, key: key, modifiers: modifiers), action, key: key, modifiers: modifiers)
    }

    private func apply(_ check: ShortcutCheck, _ action: ShortcutAction, key: String, modifiers: [Modifier]) {
        switch check {
        case .allowed: save(action, key: key, modifiers: modifiers)
        case .refused(let reason): state = .recording(refused: reason)
        case .conflict(let actions): state = .conflict(key: key, modifiers: modifiers, actions: actions)
        }
    }

    private func save(_ action: ShortcutAction, key: String, modifiers: [Modifier]) {
        cancel()
        guard let settings, let rows else { return }
        write("shortcut-\(action)", in: rows) { try await settings.setShortcut(action, key: key, modifiers: modifiers) }
    }

    private func write(_ row: String, in rows: SettingsRows, _ work: @escaping @MainActor () async throws -> Void) {
        saving = true
        rows.clearErrors("shortcut")
        let task = rows.status(row).run(work)
        Task {
            await task.value
            self.saving = false
        }
    }
}

struct ShortcutsSection: View {
    let registry: ShortcutRegistry
    let rows: SettingsRows
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    static func keyLabel(_ shortcut: Shortcut) -> String {
        keyCaps(shortcut).joined()
    }

    static func keyCaps(_ shortcut: Shortcut) -> [String] {
        guard !shortcut.key.isEmpty else { return [] }
        let symbols: [(Modifier, String)] = [(.control, "⌃"), (.alt, "⌥"), (.shift, "⇧"), (.primary, "⌘")]
        let names = [
            "Tab": "⇥", "Return": "↩", "Up": "↑", "Down": "↓", "Left": "←", "Right": "→", "Home": "↖", "End": "↘", "PageUp": "⇞",
            "PageDown": "⇟", "Space": "␣", "=": "+",
        ]
        let key = names[shortcut.key] ?? (shortcut.key.count == 1 ? shortcut.key.uppercased() : shortcut.key)
        return symbols.filter { shortcut.modifiers.contains($0.0) }.map(\.1) + [key]
    }

    var body: some View {
        let recorder = window.shortcutRecorder
        let table = registry.listed(in: settings)
        let defaults = shortcuts()
        let groups = shortcutSections()
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(5)) {
            HStack {
                Text(L("ui-settings-shortcuts"))
                    .font(Font(theme.font(.dialogTitle)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityAddTraits(.isHeader)
                Spacer()
                if let error = rows.status("shortcuts-reset").error {
                    ErrorText(text: error)
                }
                Button(L("ui-shortcut-reset-all")) { recorder.resetAll(settings: settings, rows: rows) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .disabled(!shortcutsChanged(table: table, defaults: defaults) || recorder.saving)
                    .accessibilityIdentifier("shortcuts-reset-all")
            }
            ForEach(groups, id: \.id) { group in
                let entries = table.filter { $0.group == group.id }
                if !entries.isEmpty {
                    SettingsGroup(titleID: group.title) {
                        ForEach(entries, id: \.action) { shortcut in
                            if let base = defaults.first(where: { $0.action == shortcut.action }) {
                                row(shortcut, base: base, recorder: recorder)
                                    .id(shortcut.action.labelID)
                            }
                        }
                    }
                }
            }
        }
        .onDisappear { recorder.cancel() }
        .onReceive(NotificationCenter.default.publisher(for: NSWindow.didResignKeyNotification)) { _ in recorder.cancel() }
    }

    private func row(_ shortcut: Shortcut, base: Shortcut, recorder: ShortcutRecorder) -> some View {
        let theme = settings.theme
        let action = shortcut.action
        let editing = recorder.action == action
        let error = rows.status("shortcut-\(action)").error
        var displayed = shortcut
        var conflict: String?
        if editing, case .conflict(let key, let modifiers, let actions) = recorder.state {
            displayed.key = key
            displayed.modifiers = modifiers
            conflict = actions.map { L($0.labelID) }.joined(separator: " / ")
        }
        let keys = recorder.recording == action ? L("ui-shortcut-recording") : Self.label(displayed)
        let unbound = !editing && shortcut.key.isEmpty
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        let focused = shortcut.group == .zoom && shortcut.context == .terminal
        return HStack(spacing: theme.spacing(1)) {
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(L(action.labelID)).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textEmphasis))
                if let conflict {
                    Text(L("ui-shortcut-conflict", ["key": keys, "actions": conflict])).foregroundStyle(theme.color(.statusWarn))
                } else if editing, case .recording(let refused) = recorder.state {
                    if let refused { ErrorText(text: refused, role: .small) }
                    Text(L("ui-shortcut-system"))
                } else {
                    if focused { Text(L("ui-shortcut-focused")) }
                    if shortcut != base { Text(L("ui-shortcut-default", ["key": Self.label(base)])) }
                }
                if let error { ErrorText(text: error, role: .small) }
            }
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button {
                recorder.start(action, settings: settings, rows: rows)
            } label: {
                Text(keys)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(unbound ? .textTertiary : .textEmphasis))
                    .padding(.horizontal, theme.spacing(1))
                    .frame(minHeight: CGFloat(theme.metrics.h24))
                    .background(unbound ? Color.clear : theme.color(.control), in: shape)
                    .padding(theme.spacing(0))
                    .overlay { if editing { shape.strokeBorder(theme.color(.buttonPrimary), lineWidth: CGFloat(theme.metrics.accentLine)) } }
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(recorder.saving)
            .accessibilityLabel(L(action.labelID))
            .accessibilityValue(keys)
            .accessibilityIdentifier("shortcut-\(action)")
            if conflict != nil {
                Button(L("ui-cancel")) { recorder.cancel() }
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .accessibilityIdentifier("shortcut-cancel")
                Button(L("ui-shortcut-replace")) { recorder.replace() }
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
                    .accessibilityIdentifier("shortcut-replace")
            } else if shortcut != base {
                IconButton(icon: .arrowCounterClockwise, boxed: true, labelID: "ui-shortcut-reset", identifier: "shortcut-reset-\(action)") {
                    recorder.reset(base, settings: settings, rows: rows)
                }
                .disabled(recorder.saving)
            } else {
                Color.clear.frame(width: CGFloat(theme.metrics.h24), height: 1)
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .padding(.vertical, theme.spacing(0))
        .frame(minHeight: CGFloat(editing || focused || shortcut != base || error != nil ? theme.metrics.h56 : theme.metrics.h40))
        .background(theme.color(.panel))
    }

    private static func label(_ shortcut: Shortcut) -> String {
        shortcut.key.isEmpty ? L("ui-shortcut-none") : keyLabel(shortcut)
    }
}
