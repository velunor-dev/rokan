// Adding a Windows computer in three steps. The core makes the command, checks the pasted line and words every failure.
// It closes the dialog after saving as well as after a lock, and the last content stays while the sheet leaves.
// The pasted line can be broken where the terminal wrapped it. A field of one line would turn the breaks into spaces,
// so the field takes several and the core joins them.
// Saving is announced as failed even when the reason did not change, and the keyboard returns to the pasted line.
import RokanCore
import RokanKit
import SwiftUI

struct WindowsSetupSheet: View {
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(EditorStore.self) private var editor
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @State private var last: SetupSnapshot?
    @State private var saving = false
    @State private var failure: String?
    @State private var infoFocus = 0

    private var setup: WindowsSetupStore { app.windowsSetup }

    private static var sources: [(source: SetupSource, choice: Choice<String>)] {
        [
            (.lan, Choice(value: "lan", title: L("win-setup-source-lan"), identifier: "windows-setup-lan")),
            (.lanTailscale, Choice(value: "tailscale", title: L("win-setup-source-tailscale"), identifier: "windows-setup-tailscale")),
            (.any, Choice(value: "any", title: L("win-setup-source-any"), identifier: "windows-setup-any")),
        ]
    }

    var body: some View {
        Group {
            if let shown = setup.snapshot.open ? setup.snapshot : last { dialog(shown) }
        }
        .dropdownHost()
        .onChange(of: setup.snapshot, initial: true) { _, snapshot in
            if snapshot.open { last = snapshot } else if window.sheet == .windowsSetup { window.sheet = nil }
        }
        .onChange(of: setup.snapshot.error) { _, error in
            if let error, error.field == .port { AccessibilityNotification.Announcement(error.text).post() }
        }
        .onDisappear(perform: close)
    }

    private func close() {
        setup.update { $0.close() }
    }

    private func save(connect: Bool) {
        guard !saving else { return }
        (saving, failure) = (true, nil)
        Task {
            defer { saving = false }
            let saved = await app.ai.approving(using: confirmer) { await setup.save(connect: connect, approval: $0) }
            failure = saved.message
            if case .success(.some(.some(let id))) = saved {
                window.sheet = nil
                guard connect else { return }
                let pick = window.sidebarStatus.start()
                window.sidebarStatus.finish(pick, error: await window.open(host: id, hosts: hosts, editor: editor, app: app))
            } else if let text = failure ?? setup.snapshot.error?.text {
                AccessibilityNotification.Announcement(text).post()
                infoFocus += 1
            }
        }
    }

    private func dialog(_ snapshot: SetupSnapshot) -> some View {
        let locked = saving || snapshot.busy != nil
        return FormDialog(title: L("win-setup-title"), close: close, width: .standard, windowHeight: window.size.height) {
            step(1, "win-setup-step-open") { hint("win-setup-step-open-note") }
            step(2, "win-setup-step-run") { command(snapshot).disabled(locked) }
            step(3, "win-setup-step-paste") { info(snapshot, locked: locked) }
            target(snapshot).disabled(locked)
        } actions: {
            Button(L("ui-cancel"), action: close)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("windows-setup-cancel")
            Button(L("ui-save")) { save(connect: false) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .disabled(locked)
                .accessibilityIdentifier("windows-setup-save")
            Button { save(connect: true) } label: {
                HStack(spacing: settings.theme.spacing(1)) {
                    if snapshot.busy != nil { Spinner() }
                    Text(snapshot.busy ?? L("ui-save-connect"))
                }
            }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .keyboardShortcut(.defaultAction)
            .disabled(locked)
            .accessibilityIdentifier("windows-setup-connect")
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-windows-setup")
    }

    private func step(_ number: Int, _ title: String, @ViewBuilder content: () -> some View) -> some View {
        let theme = settings.theme
        return HStack(alignment: .top, spacing: theme.spacing(2)) {
            Text(verbatim: "\(number)")
                .font(Font(theme.font(.small, weight: .semibold)))
                .foregroundStyle(theme.color(.textEmphasis))
                .frame(width: CGFloat(theme.metrics.h20), height: CGFloat(theme.metrics.h20))
                .background(theme.color(.selectionNav), in: Circle())
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(L(title))
                    .font(Font(theme.font(.body, weight: .semibold)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .frame(minHeight: CGFloat(theme.metrics.h20))
                    .accessibilityAddTraits(.isHeader)
                content()
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func hint(_ id: String) -> some View {
        let theme = settings.theme
        return Text(L(id))
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textTertiary))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func line(_ text: String, icon: Icon, color: ThemeColorName) -> some View {
        let theme = settings.theme
        return HStack(alignment: .top, spacing: theme.spacing(1)) {
            Image(icon: icon).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
            Text(verbatim: text).fixedSize(horizontal: false, vertical: true)
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(color))
    }

    @ViewBuilder private func command(_ snapshot: SetupSnapshot) -> some View {
        let theme = settings.theme
        CopyLine(
            value: snapshot.command, title: "ui-copy-command", identifier: "windows-setup-copy", note: L("win-setup-run-note"),
            fill: .background, focusOnAppear: true
        ) { pasteboard.copy(snapshot.command) }
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            ForEach(["win-setup-does-install", "win-setup-does-keep"], id: \.self) { line(L($0), icon: .check, color: .textSecondary) }
        }
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            LabeledField(title: L("win-setup-source")) {
                Dropdown(
                    titleID: "win-setup-source", identifier: "windows-setup-source", choices: Self.sources.map(\.choice),
                    selected: Self.sources.first { $0.source == snapshot.source }?.choice.value ?? "", fills: true
                ) { id in
                    if let source = Self.sources.first(where: { $0.choice.value == id })?.source { setup.update { $0.setSource(source: source) } }
                }
            }
            TextInput(
                "ui-editor-port", text: Binding { snapshot.port } set: { text in setup.update { $0.setPort(port: text) } },
                identifier: "windows-setup-port", mono: true, error: text(snapshot, .port), showsError: false
            )
            .frame(width: 2 * CGFloat(theme.metrics.h44))
        }
        if let error = text(snapshot, .port) { line(error, icon: .warning, color: .statusAlert).accessibilityIdentifier("windows-setup-port-error") }
        if snapshot.source == .any {
            line(L("win-setup-any-warning"), icon: .warning, color: .textAlert).accessibilityIdentifier("windows-setup-any-warning")
        }
    }

    @ViewBuilder private func info(_ snapshot: SetupSnapshot, locked: Bool) -> some View {
        let error = failure ?? text(snapshot, .info) ?? text(snapshot, .connection)
        CommandField(
            text: snapshot.info, placeholder: L("win-setup-placeholder"), identifier: "windows-setup-info", request: infoFocus, locked: locked,
            mono: true, lines: 3, invalid: error != nil
        ) { text in
            failure = nil
            setup.update { $0.setInfo(text: text) }
        } command: { selector in
            guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
            save(connect: true)
            return true
        }
        if let error { line(error, icon: .warning, color: .statusAlert).accessibilityIdentifier("windows-setup-info-error") }
        hint("win-setup-paste-hint")
    }

    @ViewBuilder private func target(_ snapshot: SetupSnapshot) -> some View {
        let theme = settings.theme
        let groups = hosts.snapshot.groups
        let paths = groups.paths
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            TextInput(
                "ui-editor-name", text: Binding { snapshot.name } set: { text in setup.update { $0.setName(name: text) } },
                identifier: "windows-setup-name"
            )
            LabeledField(title: L("ui-editor-group")) {
                Dropdown(
                    titleID: "ui-editor-group", identifier: "windows-setup-group",
                    choices: [Choice(value: "", title: L("ui-editor-group-none"), identifier: "windows-setup-group-none")]
                        + groups.map { Choice(value: $0.id, title: paths[$0.id] ?? $0.name, identifier: "windows-setup-group-\($0.id)") },
                    selected: snapshot.group ?? "", fills: true
                ) { id in setup.update { $0.setGroup(group: id.isEmpty ? nil : id) } }
            }
            .frame(width: 5 * CGFloat(theme.metrics.h40))
        }
        if snapshot.agentAvailable {
            HStack(spacing: theme.spacing(1)) {
                Checkbox(
                    isOn: Binding { snapshot.installAgent } set: { on in setup.update { $0.setInstallAgent(on: on) } },
                    label: L("win-setup-agent"), identifier: "windows-setup-agent"
                )
                .fixedSize()
                hint("win-setup-agent-note")
            }
        }
    }

    private func text(_ snapshot: SetupSnapshot, _ field: SetupField) -> String? {
        snapshot.error.flatMap { $0.field == field ? $0.text : nil }
    }
}
