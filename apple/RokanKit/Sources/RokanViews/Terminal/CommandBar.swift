// Per-window terminal command bar. Filling or recalling a line must never send it. Consume repeated Return
// without submitting because a search or history pick can transfer focus while Return is held. Consume focus
// requests once, even if the field has yet to mount.
//
// Rust chooses synchronized input recipients. Clear the line only when at least one terminal accepted it. History writes
// finish independently and must not overwrite a later draft. PaneTree respects the field editor's focus.
import AppKit
import Observation
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable public final class CommandBarModel {
    private var line = BarLine() {
        didSet { status = nil }
    }
    var text: String {
        get { line.text }
        set { line.text = newValue }
    }
    private(set) var requests = 0
    private(set) var focusOnAppear = false
    private(set) var status: String?

    func focus() {
        requests += 1
        focusOnAppear = true
    }

    func appeared() {
        focusOnAppear = false
    }

    func clear() {
        line = BarLine()
    }

    func fill(_ text: String) {
        line = BarLine(text: text)
        focus()
    }

    func recall(older: Bool, commands: CommandsStore) {
        if let next = commands.commands.recall(line: line, older: older) { line = next }
    }

    func submit(session: String?, commands: CommandsStore) {
        let delivery = commands.commands.send(session: session, line: text, click: .execute)
        if delivery.sent { clear() }
        status = delivery.message
    }
}

struct CommandBar: View {
    let store: SessionsStore
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(CommandsStore.self) private var commands

    static func holdsFocus(in window: NSWindow) -> Bool {
        guard let editor = window.firstResponder as? NSTextView, editor.isFieldEditor else { return false }
        return (editor.delegate as? NSTextField)?.accessibilityIdentifier() == "command-field"
    }

    static func submits(on event: NSEvent?) -> Bool {
        guard let event, event.type == .keyDown else { return true }
        return !event.isARepeat
    }

    static func placeholder(snapshot: SessionsSnapshot) -> String {
        guard snapshot.syncInput else { return L("ui-command-bar-placeholder") }
        return labelCount(id: "ui-command-bar-placeholder-all", n: receiving(snapshot))
    }

    static func receiving(_ snapshot: SessionsSnapshot) -> UInt32 {
        UInt32(snapshot.sessions.filter(\.receiving).count)
    }

    var body: some View {
        let theme = settings.theme
        let model = window.commandBar
        HStack(spacing: theme.spacing(2)) {
            if store.snapshot.syncInput {
                Label(labelCount(id: "ui-sync-active", n: Self.receiving(store.snapshot)), icon: .arrowLineRight)
                    .font(Font(theme.font(.body, weight: .semibold)))
                    .foregroundStyle(theme.color(.statusWarn))
                    .fixedSize()
                Text(verbatim: "›").foregroundStyle(theme.color(.statusWarn))
            } else if let session = store.focusedSession {
                HStack(spacing: theme.spacing(0)) {
                    Text(session.name).lineLimit(1).truncationMode(.middle).rokanTooltip(session.name, when: .truncated)
                    Text(verbatim: "›")
                }
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textSecondary))
            }
            CommandField(
                text: model.text, placeholder: Self.placeholder(snapshot: store.snapshot), identifier: "command-field",
                request: model.requests, focusOnAppear: model.focusOnAppear, mono: true, borderless: true, lines: 4
            ) {
                model.text = $0
            } command: { selector in
                switch selector {
                case #selector(NSResponder.insertNewline(_:)):
                    if Self.submits(on: NSApp.currentEvent) { model.submit(session: store.focusedSession?.id, commands: commands) }
                case #selector(NSResponder.cancelOperation(_:)): window.focusTerminal(store.focusedSession)
                case #selector(NSResponder.moveUp(_:)): model.recall(older: true, commands: commands)
                case #selector(NSResponder.moveDown(_:)): model.recall(older: false, commands: commands)
                default: return false
                }
                return true
            }
            .rokanTooltip(L("ui-command-bar-hint"))
            if let status = model.status ?? commands.snapshot.error {
                ErrorText(text: status)
                    .lineLimit(1)
                    .accessibilityIdentifier("command-status")
            }
            if store.snapshot.syncInput {
                Button(L("ui-sync-edit")) { window.sheet = .syncInput }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                Button { store.setSyncTargets([:]) } label: {
                    Label(L("ui-sync-stop"), icon: .stop).foregroundStyle(theme.color(.statusWarn))
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                .accessibilityIdentifier("command-sync-input")
            } else {
                button("ui-command-history-button", icon: .clock, identifier: "command-history-button") {
                    Task { await window.showCommandHistory(settings: settings) }
                }
                button("ui-sync-open", icon: .arrowLineRight, identifier: "command-sync-input") {
                    window.sheet = .syncInput
                }
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(minHeight: CGFloat(theme.metrics.h36))
        .background(store.snapshot.syncInput ? theme.color(.statusWarn).opacity(0.12) : theme.color(.panel))
        .onAppear { model.appeared() }
        .onChange(of: model.requests) { model.appeared() }
    }

    private func button(
        _ titleID: String, icon: Icon, identifier: String, action: @escaping @MainActor () -> Void
    ) -> some View {
        let theme = settings.theme
        return Button(action: action) {
            HStack(spacing: theme.spacing(1)) {
                Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                Text(L(titleID))
            }
            .lineLimit(1)
        }
        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
        .fixedSize()
        .accessibilityIdentifier(identifier)
    }
}
