import RokanCore
import RokanKit
import SwiftUI

struct AiCalls: View {
    let compact: Bool
    @State private var deniedOnly = false
    @Environment(AiStore.self) private var ai
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer
    @Environment(\.dockControls) private var controls
    private var theme: Theme { settings.theme }

    private static let results: [(CallResult, String)] = [
        (.completed, "ui-ai-completed"), (.denied, "ui-ai-denied"), (.timedOut, "ui-ai-timeout"),
        (.cancelled, "ui-ai-cancelled"), (.remoteStateUnknown, "ui-ai-unknown"), (.failed, "ui-ai-failed"),
    ]

    var body: some View {
        let keys = Dictionary(uniqueKeysWithValues: ai.keys.map { ($0.id, $0.name) })
        let names = Dictionary(uniqueKeysWithValues: hosts.commandTargets().map { ($0.id, $0.name) })
        let rows = compact ? (deniedOnly ? ai.history.filter { $0.result == .denied } : ai.history) : ai.calls
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(compact ? theme.metrics.h32 : theme.metrics.h44)) {
                Text(L("ui-ai-calls")).font(Font(theme.font(compact ? .body : .title, weight: .semibold)))
                Text(L("ui-ai-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                Spacer(minLength: 0)
                if compact {
                    SegControl(labelID: "ui-ai-result", choices: [
                        Choice(value: false, title: L("ui-ai-all"), identifier: "ai-recent-all"),
                        Choice(value: true, title: L("ui-ai-denied"), identifier: "ai-recent-denied",
                               detail: String(ai.history.filter { $0.result == .denied }.count)),
                    ], selected: deniedOnly, size: .compact) { deniedOnly = $0 }
                } else {
                    Button(L("ui-ai-clear")) { Task { await ai.clear(using: confirmer) } }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .disabled(ai.history.isEmpty)
                }
                IconButton(icon: .arrowClockwise, animateIcon: true, labelID: "ui-files-refresh", identifier: "ai-refresh") {
                    Task { await ai.reload() }
                }
                if compact { controls }
            }.dockMoves()
            if !compact { filters }
            CallColumns(row: nil, key: L("ui-ai-key"), host: L("ui-ai-host"))
                .foregroundStyle(theme.color(.textTertiary))
                .frame(height: CGFloat(theme.metrics.h28))
            ScrollView {
                LazyVStack(spacing: 0) {
                    if rows.isEmpty { ListRow(text: L("ui-ai-empty")) }
                    ForEach(rows, id: \.id) { row in
                        Button {
                            Task { await ai.showArguments(row) }
                        } label: {
                            CallColumns(
                                row: row, key: row.keyId.map { keys[$0] ?? $0 } ?? "—",
                                host: row.connectionId.map { names[$0] ?? $0 } ?? "—"
                            )
                            .frame(height: CGFloat(theme.metrics.h32))
                            .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("ai-call-\(row.id)")
                    }
                }.overlayScrollers()
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .background(theme.color(compact ? .panel : .background))
    }

    private var filters: some View {
        @Bindable var ai = ai
        let parties = ai.callParties()
        return PanelHeader(height: CGFloat(theme.metrics.h44)) {
            filter("ui-ai-key", id: "ai-filter-key", parties: parties.keys, selection: $ai.filter.keyId)
            filter("ui-ai-host", id: "ai-filter-host", parties: parties.hosts, selection: $ai.filter.connectionId)
            let choices = Self.results.map { Choice(value: $0.1, title: L($0.1), identifier: "ai-result-" + $0.1) }
            Dropdown(titleID: "ui-ai-result", identifier: "ai-filter-result",
                     choices: [all("ui-ai-result")] + choices,
                     selected: Self.results.first { $0.0 == ai.filter.result }?.1 ?? "", fills: true) { id in
                ai.filter.result = Self.results.first { $0.1 == id }?.0
            }
            Spacer(minLength: 0)
        }
    }

    private func all(_ title: String) -> Choice<String> {
        Choice(value: "", title: L(title) + " · " + L("ui-ai-all"), identifier: "all-" + title)
    }

    private func filter(_ title: String, id: String, parties: [CallParty], selection: Binding<String?>) -> some View {
        let choices = parties.map { Choice(value: $0.id, title: $0.name, identifier: id + "-" + $0.id) }
        return Dropdown(titleID: title, identifier: id, choices: [all(title)] + choices, selected: selection.wrappedValue ?? "", fills: true) {
            selection.wrappedValue = $0.isEmpty ? nil : $0
        }
    }

    static func time(_ stamp: Int64, seconds: Bool = true) -> String {
        dayTime(seconds: stamp, withSeconds: seconds)
    }
}

private struct CallColumns: View {
    let row: CallRow?
    let key: String
    let host: String
    @Environment(AiStore.self) private var ai
    @Environment(SettingsStore.self) private var settings
    @State private var display: CallDisplay?

    var body: some View {
        let theme = settings.theme
        let unit = theme.spacing(6)
        let time = row.map { AiCalls.time($0.at) } ?? L("ui-ai-time")
        let result = row == nil ? L("ui-ai-result") : display?.summary ?? ""
        let help: String? = switch row?.result {
        case .denied: L("ui-tip-call-denied")
        case .remoteStateUnknown: L("ui-tip-call-unknown")
        default: nil
        }
        let arguments = row == nil ? L("ui-ai-args") : display?.arguments ?? ""
        return HStack(spacing: theme.spacing(1)) {
            Text(time).numeric().rokanTooltip(time, when: .truncated).frame(width: unit * 5, alignment: .leading)
            Text(key).rokanTooltip(key, when: .truncated).frame(maxWidth: unit * 4, alignment: .leading)
            Text(host).rokanTooltip(host, when: .truncated).frame(maxWidth: unit * 4, alignment: .leading)
            Text(row == nil ? L("ui-ai-tool") : display?.tool ?? "")
                .rokanTooltip(display?.tool ?? "", when: .truncated)
                .frame(width: unit * 3, alignment: .leading)
            Text(verbatim: arguments)
                .font(Font(theme.font(row == nil ? .body : .mono)))
                .rokanTooltip(arguments, when: .truncated)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(result).foregroundStyle(theme.color(display?.alert == true ? .textAlert : .textSecondary))
                .rokanTooltip(help ?? result, when: help == nil ? .truncated : .always)
                .frame(width: unit * 5, alignment: .leading)
            Text(row == nil ? L("ui-ai-duration") : display?.duration ?? "")
                .numeric().frame(width: unit * 2, alignment: .trailing)
        }
        .lineLimit(1)
        .truncationMode(.tail)
        .padding(.horizontal, theme.spacing(2))
        .task(id: Labels.shared.language) {
            guard let row else { return }
            let value = await ai.display(row)
            if !Task.isCancelled { display = value }
        }
        .onDisappear { display = nil }
    }
}
