// Menu bar panel for one Rust tray snapshot. Give VoiceOver the connected state even when no subtitle is visible.
import RokanCore
import RokanKit
import SwiftUI

enum TrayCommand {
    case focus(String), raise(AppPage?), lock, quit, mcp(Bool, @MainActor (String?) -> Void), forward(String, TrayForwardAction)
}

struct TrayPanel: View {
    let snapshot: TraySnapshot
    let password: Bool
    let ai: AiStore
    let theme: Theme
    let busy: Bool
    var pendingSwitches: [String: Bool] = [:]
    let address: (String) -> String
    let perform: (TrayCommand) -> Void
    private let rowLimit = 8
    @State private var mcpError: String?
    @State private var pendingMcp: Bool?

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: theme.spacing(2)) {
                Text(snapshot.icon == .locked ? L("ui-lock-title") : L("ui-tray-label")).bold()
                if snapshot.icon != .locked {
                    let connected = snapshot.sessions.count { !$0.local && $0.status == .connected }
                    Text(labelCount(id: "ui-tray-sessions", n: UInt32(connected)))
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                        .accessibilityIdentifier("tray-count")
                    Spacer(minLength: 0)
                    Button { perform(.lock) } label: {
                        Image(icon: .lock).glyph(CGFloat(theme.metrics.iconSmall)).frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
                    }
                    .buttonStyle(.plain)
                    .disabled(!password)
                    .foregroundStyle(theme.color(password ? .textSecondary : .textDisabled))
                    .rokanTooltip(L(password ? "ui-action-lock" : "ui-tray-lock-disabled"))
                    .accessibilityLabel(L("ui-action-lock"))
                    .accessibilityIdentifier("tray-lock")
                } else {
                    Spacer(minLength: 0)
                }
            }
            .padding(.leading, theme.spacing(3)).padding(.trailing, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h36))
            separator
            if snapshot.icon != .locked {
                ViewThatFits(in: .vertical) {
                    sections.fixedSize(horizontal: false, vertical: true)
                    ScrollView { sections.overlayScrollers() }
                }
                separator
                HStack(spacing: theme.spacing(2)) {
                    Text(L("ui-ai-mcp"))
                    Spacer(minLength: 0)
                    Text(labelCount(id: "ui-tray-today", n: ai.callsToday))
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    Toggle(L("ui-ai-mcp"), isOn: Binding(get: { pendingMcp ?? ai.servers.mcpEnabled }, set: { enabled in
                        mcpError = nil
                        pendingMcp = enabled
                        perform(.mcp(enabled) { error in
                            mcpError = error
                            pendingMcp = nil
                        })
                    }))
                        .toggleStyle(RokanToggle()).labelsHidden()
                        .disabled(pendingMcp != nil)
                        .accessibilityIdentifier("tray-mcp")
                }
                .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h32))
                .task { await ai.refreshHistory() }
                if let mcpError { ErrorText(text: mcpError).accessibilityIdentifier("tray-mcp-error").padding(.horizontal, theme.spacing(3)) }
                if let error = ai.servers.lastError {
                    ErrorText(text: error).padding(.horizontal, theme.spacing(3))
                }
                separator
            }
            HStack(spacing: theme.spacing(1)) {
                Button { perform(.raise(nil)) } label: {
                    Text(L("ui-tray-open")).frame(maxWidth: .infinity)
                }
                .accessibilityIdentifier("tray-open")
                Button(L("ui-tray-quit")) { perform(.quit) }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                    .accessibilityIdentifier("tray-quit")
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            .padding(theme.spacing(2))
        }
        .frame(width: CGFloat(theme.metrics.h40) * 7)
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .floating(shadow: false)
        .disabled(busy)
        .colorScheme(.dark)
    }

    private var separator: some View { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }

    private var sections: some View {
        VStack(alignment: .leading, spacing: 0) {
            if !snapshot.sessions.isEmpty {
                heading(L("ui-sidebar-sessions"))
                ForEach(snapshot.sessions.prefix(rowLimit), id: \.id) { session($0) }
                more(snapshot.sessions.count, page: .terminal, identifier: "tray-more-sessions")
            }
            if !snapshot.forwards.isEmpty {
                if !snapshot.sessions.isEmpty { separator }
                heading(L("ui-nav-forwards"))
                ForEach(snapshot.forwards.prefix(rowLimit), id: \.id) { forward($0) }
                more(snapshot.forwards.count, page: .forwards, identifier: "tray-more-forwards")
            }
            if snapshot.counts.transfers > 0 {
                if !snapshot.sessions.isEmpty || !snapshot.forwards.isEmpty { separator }
                heading(L("ui-nav-transfers"))
                ForEach(snapshot.transfers.prefix(rowLimit), id: \.id) { row in
                    Button { perform(.raise(.transfers)) } label: {
                        HStack(spacing: theme.spacing(1)) {
                            Image(icon: row.direction == .download ? .arrowLineDown : .arrowLineUp).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityLabel(row.direction.label)
                            Text(row.name).lineLimit(1).rokanTooltip(row.name, when: .truncated).truncationMode(.middle)
                            Spacer(minLength: 0)
                            Text([row.percent.map { "\($0)%" }, row.speed].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "))
                                .numeric().fixedSize()
                        }
                        .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
                        .background(alignment: .leading) {
                            GeometryReader { proxy in
                                theme.color(.text).opacity(0.08).frame(width: proxy.size.width * CGFloat(row.percent ?? 0) / 100)
                            }
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityValue(row.percent.map { "\($0)%" } ?? row.speed)
                    .accessibilityIdentifier("tray-transfer-\(row.id)")
                }
                more(snapshot.transfers.count, page: .transfers, identifier: "tray-more-transfers")
            } else if snapshot.sessions.isEmpty && snapshot.forwards.isEmpty {
                Text(L("ui-tray-idle"))
                    .foregroundStyle(theme.color(.textSecondary))
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
            }
        }
        .padding(.vertical, theme.spacing(1))
    }

    private func heading(_ title: String) -> some View {
        Text(title).groupLabel(theme)
            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h24))
            .accessibilityAddTraits(.isHeader)
    }

    private func session(_ row: TraySession) -> some View {
        let title = row.title ?? row.name
        let attention = row.attention && row.status != .failed
        let status: String? = switch row.status {
        case _ where attention: L("ui-tray-notification")
        case .connecting: L("session-status-connecting")
        case .reconnecting: L("ui-tray-reconnecting")
        case .disconnected: L("ui-tray-disconnected")
        case .failed: L("ui-failed")
        case .connected: nil
        }
        let dot: ThemeColorName = row.attention || row.status == .failed ? .statusAlert : row.status == .connected ? .statusOk : .textTertiary
        return Button { perform(.focus(row.id)) } label: {
            HStack(spacing: theme.spacing(2)) {
                if row.local {
                    Image(icon: .terminalWindow).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                } else {
                    Dot(style: row.status == .disconnected ? .hollow(dot) : .filled(dot))
                }
                Text(title).lineLimit(1).rokanTooltip(title, when: .truncated)
                if attention {
                    Image(icon: .bell).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.statusAlert)).accessibilityHidden(true)
                }
                Spacer(minLength: 0)
                Text(row.name).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary)).lineLimit(1).rokanTooltip(row.name, when: .truncated)
            }
            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28)).contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title == row.name ? title : "\(title), \(row.name)")
        .accessibilityValue(status ?? L("ui-host-status-connected"))
        .accessibilityIdentifier("tray-session-\(row.id)")
    }

    private func forward(_ row: TrayForward) -> some View {
        let name = row.name.isEmpty ? address(row.id) : row.name
        return HStack(spacing: theme.spacing(2)) {
            Text(name).font(Font(theme.font(.small))).numeric().lineLimit(1)
            Spacer(minLength: 0)
            if row.state == .failed {
                Text(L("ui-failed")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            }
            Toggle(name, isOn: Binding(get: { pendingSwitches[row.id] ?? (row.action == .stop) }, set: { on in
                if row.action != nil { perform(.forward(row.id, on ? .start : .stop)) }
            }))
            .toggleStyle(RokanToggle())
            .labelsHidden()
            .disabled(row.action == nil)
            .accessibilityIdentifier("tray-forward-\(row.id)")
        }
        .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
    }

    @ViewBuilder private func more(_ count: Int, page: AppPage, identifier: String) -> some View {
        if count > rowLimit {
            Button(labelCount(id: "ui-tray-more", n: UInt32(count - rowLimit))) { perform(.raise(page)) }
                .buttonStyle(.plain).foregroundStyle(theme.color(.textSecondary))
                .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h28))
                .accessibilityIdentifier(identifier)
        }
    }
}
