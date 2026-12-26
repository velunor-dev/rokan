import RokanCore
import RokanKit
import SwiftUI

struct AiSwitch: View {
    let mcp: Bool
    let identifier: String
    var port: String?
    @Environment(AiStore.self) private var ai

    var body: some View {
        let on = mcp ? ai.servers.mcpEnabled : ai.servers.cliEnabled
        SavingToggle(title: L(mcp ? "ui-ai-mcp" : "ui-ai-cli"), on: on) { enabled in
            if mcp { await ai.configureMcp(enabled, port: port.flatMap(mcpPort(text:)) ?? ai.servers.mcpPort) }
            else { await ai.configureCli(enabled) }
        }
        .toggleStyle(RokanToggle())
        .labelsHidden()
        .disabled(port.map { !mcpSwitchable(enabled: on, port: $0) } ?? false)
        .accessibilityIdentifier(identifier)
    }
}

struct AiSettings: View {
    @Environment(AppModel.self) private var app
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @State private var port = ""
    private var value: UInt16? { mcpPort(text: port) }

    var body: some View {
        PausedKeysBanner()
        if ai.pausedKeyCount > 0 { PausedKeysList() }
        SettingsGroup(titleID: "ui-ai-services") {
            SettingRow(titleID: "ui-ai-mcp", hintID: ai.servers.mcpListening ? "ui-ai-listening" : "ui-ai-stopped",
                       error: ai.error ?? ai.servers.lastError) {
                AiSwitch(mcp: true, identifier: "settings-ai-mcp", port: port)
            }.rokanTooltip(L("ui-tip-mcp"))
            SettingRow(titleID: "ui-ai-port", hintID: "ui-ai-port-hint", error: nil) {
                TextInput("ui-ai-port", text: $port, identifier: "settings-ai-port", mono: true,
                          error: !port.isEmpty && value == nil ? L("ui-ai-port-hint") : nil, showsLabel: false) {
                    guard let value else { return }
                    if value != ai.servers.mcpPort {
                        Task { await ai.configureMcpPort(value) }
                    }
                }
                .frame(width: CGFloat(settings.theme.metrics.editorNavWidth))
            }
            SettingRow(titleID: "ui-ai-cli", hintID: ai.servers.socketListening ? "ui-ai-listening" : "ui-ai-stopped", error: nil) {
                AiSwitch(mcp: false, identifier: "settings-ai-cli")
            }.rokanTooltip(L("ui-tip-cli"))
            SettingRow(titleID: "ui-ai-keys", error: nil) {
                Button(L("ui-ai-open")) {
                    ai.section = .keys
                    app.navigate(to: .ai)
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .accessibilityIdentifier("settings-ai-open")
            }
        }
        .task { await ai.reload(keysOnly: true) }
        .onChange(of: ai.servers.mcpPort, initial: true) { _, value in port = String(value) }
    }
}

struct AiClients: View {
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @Environment(\.filePicker) private var picker
    @Environment(\.pasteboard) private var board

    var body: some View {
        let theme = settings.theme
        ScrollView {
            VStack(alignment: .leading, spacing: theme.spacing(4)) {
                Text(L("ui-ai-clients")).font(Font(theme.font(.dialogTitle)))
                SettingsGroup(titleID: "ui-ai-mcp") {
                    SettingRow(title: ai.servers.mcpAddress, hint: L("ui-ai-setup-mcp"), error: nil) {
                        IconButton(icon: .copy, labelID: "ui-menu-copy", identifier: "ai-clients-copy") { board.copy(ai.servers.mcpAddress) }
                    }
                    SettingRow(titleID: "ui-ai-key", error: nil) {
                        Button(L("ui-ai-new")) { ai.edit() }.buttonStyle(RokanButtonStyle(kind: .secondary))
                    }
                }
                SettingsGroup(titleID: "ui-ai-cli") {
                    SettingRow(titleID: "ui-ai-install-cli", hintID: "ui-ai-setup-cli", error: nil) {
                        Button(L(ai.cli == .installed ? "ui-ai-installed" : "ui-ai-install-cli")) {
                            Task { await ai.installCli() }
                        }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .accessibilityIdentifier("ai-install-cli")
                    }
                    if case .needsAdmin(let command) = ai.cli {
                        VStack(alignment: .leading, spacing: theme.spacing(2)) {
                            Text(L("ui-ai-admin"))
                            CopyLine(value: command, title: "ui-menu-copy", identifier: "ai-copy-admin") { board.copy(command) }
                        }
                        .padding(theme.spacing(3)).frame(maxWidth: .infinity, alignment: .leading).background(theme.color(.panel))
                    }
                    SettingRow(titleID: "ui-ai-install-skill", hint: ai.skill ?? L("ui-ai-skill"), error: nil) {
                        Button(L("ui-ai-install-skill")) { Task { await ai.installSkill(dir: nil, using: confirmer) } }
                            .buttonStyle(RokanButtonStyle(kind: .secondary))
                            .accessibilityIdentifier("ai-install-skill")
                        Button(L("ui-ai-install-other")) {
                            Task {
                                if let dir = await picker.pick(directory: true, types: []) {
                                    await ai.installSkill(dir: dir, using: confirmer)
                                }
                            }
                        }.buttonStyle(RokanButtonStyle(kind: .text))
                    }
                }.disabled(ai.installing)
            }
            .frame(maxWidth: theme.spacing(6) * 25, alignment: .leading)
            .padding(theme.spacing(5))
            .frame(maxWidth: .infinity, alignment: .leading)
            .overlayScrollers()
        }
    }
}

private struct PausedKeysList: View {
    @Environment(AiStore.self) private var ai
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let names = AiNames(hosts)
        let theme = settings.theme
        SettingsGroup(titleID: "ui-ai-keys") {
            ForEach(ai.keys.filter { $0.paused && $0.revokedAt == nil }, id: \.id) { key in
                HStack(spacing: theme.spacing(2)) {
                    VStack(alignment: .leading, spacing: theme.spacing(1)) {
                        Text(key.name)
                        Text(verbatim: key.tier.permission + " · " + names.summary(key))
                            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    }
                    Spacer()
                    Text(L("ui-cloud-key-paused")).foregroundStyle(theme.color(.statusWarn))
                    EnableKeyButton(key: key)
                }
                .padding(theme.spacing(3)).background(theme.color(.panel))
            }
        }
    }
}
