// Transfer detail follows the selected ID even when the page filter hides the row.
// Only claim SHA-256 verification when Rust confirms it.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct TransferDetailModel {
    struct Line: Equatable {
        var id: String
        var title: String?
        var value: String
        var color: ThemeColorName
        var mono: Bool
    }

    struct Peer: Equatable {
        var id: String
        var time: String
        var text: String
    }

    let id: String
    var name: String
    var direction: TransferDirection
    var progress: String
    var fraction: Double?
    var amount: String
    var chart: Chart?
    var speeds: String
    var lines: [Line]
    var peers: [Peer]
    var skipped: [String]
    var failures: [TransferIssue]
    var actions: [TransferAction]
    var download: Bool
    var revealable: Bool

    static func clock(_ at: Int64) -> String {
        dayTime(seconds: at, withSeconds: true, now: at)
    }

    init(row: TransferRow, detail: TransferDetail?, peers: [TransferRow], rate: UInt32 = 0, now: Date) {
        let (remote, local) = row.direction == .download ? (row.from, row.to) : (row.to, row.from)
        let folder = row.folder ? detail : nil
        let files = folder.map { $0.files > 0 ? "\($0.files)" : "" } ?? ""
        let finish = transferFinish(total: row.total, moved: row.moved, rate: row.rate, now: Int64(now.timeIntervalSince1970)).map(Self.clock) ?? ""
        id = row.id
        name = row.name
        direction = row.direction
        progress = [row.percent.map { "\($0)%" } ?? "", row.eta].filter { !$0.isEmpty }.joined(separator: " · ")
        fraction = row.state == .done ? nil : row.percent.map { Double(min($0, 100)) / 100 }
        amount = transferAmount(moved: row.moved, total: row.total)
        chart = row.rates.isEmpty
            ? nil : Chart.recent(above: [Chart.Series(values: row.rates.map { $0.map { Double($0) } }, color: .chartBlue, dashed: false)])
        speeds = [
            row.speed.isEmpty ? "" : L("ui-transfers-speed-current", ["speed": row.speed]),
            row.average.isEmpty ? "" : L("ui-transfers-speed-average", ["speed": row.average]),
        ].filter { !$0.isEmpty }.joined(separator: " · ")
        lines = [
            Line(id: "status", title: row.state == .failed ? nil : L("ui-transfers-status"),
                 value: row.doneAt.isEmpty ? row.status : L("ui-transfers-scope-done") + " · " + row.doneAt, color: row.statusColor, mono: false),
            Line(id: "note", value: row.note, color: .textTertiary, mono: false),
            Line(id: "host", title: L("ui-forward-host"), value: row.host, color: .text, mono: false),
            Line(id: "remote", title: L("ui-transfers-remote-directory"), value: remote, color: .text, mono: true),
            Line(id: "local", title: L("ui-transfers-local-directory"), value: local, color: .text, mono: true),
            Line(id: "started", title: L("ui-transfers-started"), value: row.started.map(Self.clock) ?? "", color: .text, mono: true),
            Line(id: "finish", title: L("ui-transfers-finish"), value: finish, color: .text, mono: true),
            Line(id: "files", title: L("ui-transfers-files"), value: files, color: .text, mono: false),
            Line(id: "protocol", title: L("ui-transfers-protocol"), value: L("ui-transfers-protocol-sftp"), color: .text, mono: false),
            Line(id: "connection", title: L("ui-transfers-connection"), value: L("ui-transfers-reuse"), color: .text, mono: false),
            Line(id: "rate", title: L("ui-transfers-rate"), value: transferRateText(rate: rate), color: .text, mono: true),
            Line(id: "resume", title: L("ui-transfers-resume"), value: L("ui-transfers-resume-supported"), color: .text, mono: false),
            Line(
                id: "check", title: L("ui-transfers-check"),
                value: L(detail?.verified == true ? "ui-transfers-check-sha256" : "ui-transfers-check-size"), color: .text, mono: false
            ),
        ].filter { !$0.value.isEmpty }
        self.peers = peers.map { peer in
            let time = switch peer.state {
            case .done: peer.doneAt
            case .failed: L("ui-transfers-scope-failed")
            case .paused: L("transfer-status-paused")
            case .queued, .waiting: L("ui-transfers-scope-queued")
            case .preparing, .running, .verifying, .reconnecting: L("ui-transfers-scope-running")
            }
            return Peer(id: peer.id, time: time, text: [peer.name, peer.size].filter { !$0.isEmpty }.joined(separator: " · "))
        }
        skipped = folder?.skipped ?? []
        failures = folder?.failures ?? []
        actions = row.actions.filter { $0 != .copyRemotePath }
        download = row.direction == .download
        revealable = row.actions.contains(.reveal)
    }
}

struct TransferDetailPanel: View {
    @Environment(TransfersStore.self) private var transfers
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.revealer) private var revealer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.dockControls) private var dockControls

    private static let outcome = ["status", "note"]
    private static let policies: [ConflictPolicy] = [.ask, .overwrite, .skip]

    private static func name(_ policy: ConflictPolicy) -> String {
        switch policy {
        case .ask: "ask"
        case .overwrite: "overwrite"
        case .skip: "skip"
        }
    }

    private static func title(_ policy: ConflictPolicy) -> String {
        switch policy {
        case .ask: L("ui-transfers-conflict-ask")
        case .overwrite: L("ui-transfers-conflict-overwrite")
        case .skip: L("ui-transfers-conflict-skip")
        }
    }

    var body: some View {
        let snapshot = transfers.snapshot
        if let row = transfers.selection.flatMap({ transfers.row($0) }) {
            let actions = TransferActions(store: transfers, status: window.transfersStatus, revealer: revealer, pasteboard: pasteboard)
            content(TransferDetailModel(row: row, detail: transfers.detail, peers: snapshot.peers, rate: snapshot.rate, now: Date()), actions: actions)
        }
    }

    private func content(_ model: TransferDetailModel, actions: TransferActions) -> some View {
        let theme = settings.theme
        let smallMono = Font.system(size: CGFloat(theme.metrics.caption), design: .monospaced)
        return VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Image(icon: model.direction == .download ? .arrowDown : .arrowUp).glyph(CGFloat(theme.metrics.icon))
                    .foregroundStyle(theme.color(.textTertiary))
                    .accessibilityLabel(model.direction.label)
                Text(model.name)
                    .font(Font(theme.font(.title)))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                ForEach(model.actions, id: \.self) { action in
                    let (title, name, icon) = TransferActions.label(action)
                    IconButton(
                        icon: icon, color: .textSecondary, labelID: "", label: title,
                        identifier: "transfer-detail-\(name)"
                    ) {
                        actions.perform(action, row: model.id)
                    }
                    .rokanTooltip(title)
                }
                dockControls
            }
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 0) {
                    DetailGroup(title: L("ui-transfers-progress"), meta: model.progress) {
                        LiveMonitor.usage(
                            theme, L("ui-transfers-transferred"), .init(text: model.amount, level: .normal, fraction: model.fraction),
                            identifier: "transfer-detail-amount"
                        )
                        ForEach(model.lines.filter { Self.outcome.contains($0.id) }, id: \.id) { line($0) }
                        if !model.speeds.isEmpty {
                            KeyValueLine(title: L("transfers-column-speed"), value: model.speeds, identifier: "transfer-detail-speeds")
                        }
                        if let chart = model.chart {
                            AreaChart(
                                chart: chart, height: CGFloat(theme.metrics.chartHeight), label: L("ui-transfers-speed-history"),
                                value: model.speeds, identifier: "transfer-detail-speed", axis: [rate(bytesPerSecond: UInt64(chart.top))]
                            )
                        }
                    }
                    DetailGroup(title: L("ui-transfers-detail")) {
                        ForEach(model.lines.filter { !Self.outcome.contains($0.id) }, id: \.id) { self.line($0) }
                    }
                    if !model.skipped.isEmpty {
                        list(titleID: "ui-transfers-skipped", identifier: "transfer-detail-skipped") {
                            ForEach(Array(model.skipped.enumerated()), id: \.offset) { _, name in
                                Text(name)
                                    .font(Font(theme.font(.mono)))
                                    .foregroundStyle(theme.color(.text))
                            }
                        }
                    }
                    if !model.failures.isEmpty {
                        list(titleID: "ui-transfers-failures", identifier: "transfer-detail-failures") {
                            ForEach(Array(model.failures.enumerated()), id: \.offset) { _, failure in
                                VStack(alignment: .leading, spacing: 0) {
                                    Text(failure.name)
                                        .font(Font(theme.font(.mono)))
                                        .foregroundStyle(theme.color(.text))
                                    ErrorText(text: failure.reason, role: .small)
                                }
                                .accessibilityElement(children: .combine)
                            }
                            }
                    }
                    after(model, actions: actions)
                    if !model.peers.isEmpty {
                        DetailGroup(title: L("ui-transfers-same-host"), meta: String(model.peers.count)) {
                            ForEach(model.peers, id: \.id) { peer in
                                HStack(spacing: theme.spacing(2)) {
                                    Text(peer.time)
                                        .font(smallMono)
                                        .foregroundStyle(theme.color(.textTertiary))
                                        .frame(width: CGFloat(theme.metrics.timeColumnWidth), alignment: .leading)
                                    Text(peer.text)
                                        .font(Font(theme.font(.body)))
                                        .foregroundStyle(theme.color(.text))
                                        .truncationMode(.middle)
                                }
                                .lineLimit(1)
                                .padding(.horizontal, theme.spacing(2))
                                .frame(height: CGFloat(theme.metrics.h28))
                                .accessibilityElement(children: .combine)
                                .accessibilityIdentifier("transfer-detail-peer-\(peer.id)")
                            }
                        }
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("transfer-detail-peers")
                    }
                }
                .overlayScrollers(fade: .panel)
            }
            .background(theme.color(.panel))
            conflict
                .padding(theme.spacing(2))
                .background(theme.color(.panel))
                .overlay(alignment: .top) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("transfer-detail")
    }

    @ViewBuilder private func line(_ line: TransferDetailModel.Line) -> some View {
        if let title = line.title {
            KeyValueLine(title: title, value: line.value, mono: line.mono, color: line.color, identifier: "transfer-detail-\(line.id)")
        } else {
            Text(line.value)
                .font(Font(settings.theme.font(.body)))
                .foregroundStyle(settings.theme.color(line.color))
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, settings.theme.spacing(2))
                .padding(.vertical, settings.theme.spacing(0))
                .accessibilityIdentifier("transfer-detail-\(line.id)")
        }
    }

    private func after(_ model: TransferDetailModel, actions: TransferActions) -> some View {
        let theme = settings.theme
        let status = window.transfersStatus
        return DetailGroup(title: L("ui-transfers-after")) {
            HStack(spacing: theme.spacing(2)) {
                if model.download {
                    ActionButton("ui-transfers-action-reveal", icon: .folder, identifier: "transfer-detail-after-reveal", busy: false, error: nil) {
                        actions.perform(.reveal, row: model.id)
                    }
                    .disabled(!model.revealable)
                }
                Spacer(minLength: 0)
                Text(L("ui-transfers-notify")).accessibilityHidden(true)
                Toggle(L("ui-transfers-notify"), isOn: Binding(get: { status.value(settings.snapshot.transferNotice) }, set: { on in
                    status.run(pending: on) { try await settings.setTransferNotice(on) }
                }))
                .toggleStyle(RokanToggle())
                .labelsHidden()
                .accessibilityIdentifier("transfer-detail-notify")
            }
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.text))
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h40))
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("transfer-detail-after")
    }

    private var conflict: some View {
        let theme = settings.theme
        let model = TransfersPageModel(store: transfers, status: window.transfersStatus)
        let choices = Self.policies.map {
            Choice(value: Self.name($0), title: Self.title($0), identifier: "transfers-policy-\(Self.name($0))")
        }
        return HStack(spacing: theme.spacing(2)) {
            Text(L("ui-transfers-conflict"))
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textTertiary))
                .lineLimit(1)
                .accessibilityHidden(true)
            Dropdown(
                titleID: "ui-transfers-conflict", identifier: "transfers-conflict", choices: choices,
                selected: Self.name(transfers.snapshot.conflict)
            ) { value in
                guard let policy = Self.policies.first(where: { Self.name($0) == value }) else { return }
                Task { await model.setConflict(policy) }
            }
            .fixedSize()
            Spacer(minLength: 0)
        }
    }

    private func list(titleID: String, identifier: String, @ViewBuilder rows: () -> some View) -> some View {
        DetailGroup(title: L(titleID)) {
            VStack(alignment: .leading, spacing: settings.theme.spacing(1), content: rows)
                .frame(maxWidth: .infinity, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
                .textSelection(.enabled)
                .padding(.horizontal, settings.theme.spacing(2))
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(identifier)
    }
}
