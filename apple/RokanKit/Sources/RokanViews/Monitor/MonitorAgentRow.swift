// Agent actions stay with the host that initiated them. The store only starts the operation,
// so progress and failure come from the model. Uninstall requires confirmation for that host.
//
// For the pages that are compared with the boards: no mock host has an OpenSSH server that Rokan installed, and none
// blocks its agent, so askAboutOpenssh and the last panel of AgentGallery take the words of the core for them.
import RokanCore
import RokanKit
import SwiftUI

struct MonitorAgentRow: View {
    let agent: MonitorDisplay.Agent
    let error: String?
    let act: @MainActor (MonitorDisplay.AgentAction) -> Void
    @Environment(SettingsStore.self) private var settings

    @discardableResult static func act(
        _ action: MonitorDisplay.AgentAction, connection: String, store: MonitorStore, status: PickStatus,
        confirmer: any Confirmer
    ) -> Task<Void, Never> {
        switch action {
        case .install, .reinstall, .authorize, .retry:
            return status.run { try await store.installAgent(connection: connection) }
        case .uninstall:
            return status.run {
                var asked: Confirmation?
                let answer = await confirmer.ask {
                    asked = await store.uninstallConfirmation(connection: connection).map(question)
                    return asked
                }
                guard answer == .action else { return }
                try await store.uninstallAgent(connection: connection, removeOpenssh: asked?.option?.on == true)
            }
        }
    }

    static func question(_ text: UninstallPrompt) -> Confirmation {
        Confirmation(
            title: text.title, message: text.message,
            action: text.action, cancel: L("ui-cancel"), identifier: "monitor-agent-uninstall",
            warning: text.warning, stopsTitle: text.stopsTitle, stops: text.stops,
            keepsTitle: text.keepsTitle, keeps: text.keeps, option: text.openssh.map { ConfirmationOption(label: $0.label, note: $0.note) }
        )
    }

    static func failure(_ agent: MonitorDisplay.Agent, acted: String?, error: String?) -> String? {
        acted == agent.connection ? error : nil
    }

    static func button(
        _ action: MonitorDisplay.AgentAction, identifier: String? = nil, error: String? = nil,
        act: @escaping @MainActor () -> Void
    ) -> ActionButton {
        ActionButton(
            monitorActionLabel(action: action), icon: nil, identifier: identifier ?? (action == .uninstall ? "monitor-agent-uninstall" : "monitor-agent-install"),
            busy: false, error: error, action: act
        )
    }

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(1)) {
                if agent.busy {
                    Spinner()
                        .frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
                        .accessibilityIdentifier("monitor-agent-busy")
                }
                Text(verbatim: agent.text)
                    .foregroundStyle(theme.color(.text))
                    .accessibilityIdentifier("monitor-agent-text")
            }
            let install = agent.actions == [.install] && agent.detail != nil
            if let detail = agent.detail {
                HStack(spacing: theme.spacing(1)) {
                    Text(verbatim: detail)
                        .foregroundStyle(theme.color(.textTertiary))
                        .accessibilityIdentifier("monitor-agent-detail-line")
                    if install {
                        Spacer(minLength: 0)
                        buttons.fixedSize()
                    }
                }
            }
            if let note = agent.note {
                Group {
                    if agent.failed { ErrorText(text: note, role: .small) }
                    else { Text(verbatim: note).foregroundStyle(theme.color(.textTertiary)) }
                }
                .accessibilityIdentifier("monitor-agent-note")
            }
            if let error, !error.isEmpty {
                ErrorText(text: error, role: .small)
                    .accessibilityIdentifier("monitor-agent-error")
            }
            if !install && !agent.actions.isEmpty {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: theme.spacing(1)) { buttons }.fixedSize()
                    VStack(alignment: .leading, spacing: theme.spacing(1)) { buttons }
                }
            }
        }
        .font(Font(theme.font(.small)))
        .frame(maxWidth: .infinity, alignment: .leading)
        .fixedSize(horizontal: false, vertical: true)
    }

    private var buttons: some View {
        ForEach(agent.actions, id: \.self) { action in
            Self.button(action) { act(action) }
                .buttonStyle(RokanButtonStyle(kind: action == .uninstall && agent.failed ? .text : .secondary, size: .compact))
        }
    }
}

struct AgentRequired: View {
    let title: String
    let connection: String
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var monitor
    @Environment(\.confirmer) private var confirmer
    @State private var changing = PickStatus()

    var body: some View {
        let theme = settings.theme
        let agent = monitor.agent(connection: connection)
        if let agent, agent.state != .absent {
            MonitorAgentRow(agent: MonitorDisplay.agent(connection, agent), error: changing.error) { action in
                MonitorAgentRow.act(action, connection: connection, store: monitor, status: changing, confirmer: confirmer)
            }
            .padding(.horizontal, theme.spacing(3))
            .padding(.vertical, theme.spacing(1))
        } else {
            VStack(spacing: theme.spacing(1)) {
                Text(verbatim: title).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis))
                if let purpose = agent?.purpose {
                    Text(verbatim: purpose).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textTertiary))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityIdentifier("monitor-agent-detail")
                }
                if let detail = agent?.detail {
                    Text(verbatim: detail).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .accessibilityIdentifier("monitor-agent-detail-line")
                }
                if let agent, agent.failed { ErrorText(text: agent.note) }
                ActionButton("ui-manage-install", icon: nil, identifier: "monitor-agent-install",
                             busy: changing.isWriting, error: changing.error) {
                    MonitorAgentRow.act(.install, connection: connection, store: monitor, status: changing, confirmer: confirmer)
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            }
            .multilineTextAlignment(.center)
            .padding(.horizontal, theme.spacing(5))
            .padding(.vertical, theme.spacing(5) * 2)
        }
    }
}

#if canImport(RokanMock)
extension MonitorStore {
    public func askAboutOpenssh(connection: String, confirmer: any Confirmer) async {
        guard var prompt = await uninstallConfirmation(connection: connection) else { return }
        prompt.openssh = OpensshOption(label: L("win-openssh-remove"), note: L("win-openssh-remove-note"))
        _ = await confirmer.ask(MonitorAgentRow.question(prompt))
    }
}

public struct AgentGallery: View {
    let hosts: [(name: String, id: String)]
    @Environment(SettingsStore.self) private var settings
    @Environment(MonitorStore.self) private var monitor

    public init(hosts: [(name: String, id: String)]) {
        self.hosts = hosts
    }

    public var body: some View {
        let theme = settings.theme
        let width = CGFloat(theme.metrics.detailWidth)
        LazyVGrid(columns: Array(repeating: GridItem(.fixed(width), spacing: theme.spacing(3), alignment: .top), count: 3), spacing: theme.spacing(3)) {
            ForEach(hosts, id: \.id) { host in
                panel(host.name) { AgentRequired(title: monitor.agent(connection: host.id)?.text ?? "", connection: host.id) }
            }
            if let host = hosts.first, let agent = monitor.agent(connection: host.id) {
                panel("pc-blocked") {
                    MonitorAgentRow(agent: MonitorDisplay.agent(host.id, blocked(agent)), error: nil) { _ in }
                        .padding(.horizontal, theme.spacing(3))
                        .padding(.vertical, theme.spacing(1))
                }
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(theme.color(.background))
    }

    private func panel(_ title: String, @ViewBuilder content: @escaping () -> some View) -> some View {
        PanelShell(title: title, trailing: { EmptyView() }, content: content)
    }

    private func blocked(_ agent: MonitorAgent) -> MonitorAgent {
        var agent = agent
        (agent.state, agent.failed, agent.detail, agent.note) = (.blocked, true, nil, L("win-agent-blocked"))
        return agent
    }
}
#endif
