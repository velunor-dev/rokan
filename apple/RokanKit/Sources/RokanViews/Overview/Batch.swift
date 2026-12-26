// A confirmation captures the displayed hosts and command. A later selection never changes its targets.
// The core notifies twice a second while a run is active. Read batchRuns where a method of the core decides, so that
// the view follows the run.
// All hosts are in the table while a window picks some, those with a card too. The core counts the windows, so every
// change of `active` is passed on from here, whoever makes it. A window that never picked any says nothing.
import RokanCore
import RokanKit
import SwiftUI

extension BatchRequest: Identifiable { public var id: Self { self } }

@MainActor @Observable final class BatchState {
    private let window = UUID().uuidString
    @ObservationIgnored weak var hosts: HostsStore? { didSet { if active && hosts !== oldValue { tell() } } }
    var active = false { didSet { if active != oldValue { tell() } } }
    var checked: Set<String> = []
    var command = ""
    var request: BatchRequest?
    var run: UInt64?
    var expanded: Set<String> = []
    var full: Set<String> = []
    var error: String?

    private func tell() { hosts?.setBatch(window: window, on: active) }

    func toggle(_ ids: [String]) {
        if checked.isSuperset(of: ids) { checked.subtract(ids) } else { checked.formUnion(ids) }
    }

    func reset() {
        active = false
        checked = []
        request = nil
        command = ""
        error = nil
        select(nil)
    }

    func select(_ id: UInt64?) {
        run = id
        expanded = []
        full = []
    }

    func confirm(_ batches: Batches) {
        ask { try batches.request(hosts: Array(checked), command: command) }
    }

    func ask(_ ask: () throws -> BatchRequest) {
        do {
            request = try ask()
            error = nil
        } catch {
            self.error = error.message
        }
    }

    func execute(_ confirmed: BatchRequest, app: AppModel, window: WindowState, settings: SettingsStore) {
        guard request == confirmed else { return }
        request = nil
        error = nil
        do {
            select(try app.batches.start(request: confirmed))
            app.refreshBatches()
            Task {
                await window.editLayout(page: "overview", panels: [
                    PanelSlot(id: "overview-bottom", dock: .bottom), PanelSlot(id: "batch-results", dock: .bottom)
                ], settings: settings, .activate(panel: "batch-results"))
            }
        } catch {
            self.error = error.message
        }
    }
}

#if canImport(RokanMock)
extension WindowState {
    public func showBatchResults(app: AppModel, hosts: HostsStore) async {
        let targets = hosts.commandTargets().filter { ["0000", "0002", "0004"].contains(String($0.id.suffix(4))) }
        batch.active = true
        batch.checked = Set(targets.map(\.id))
        batch.command = "sudo apt update"
        batch.confirm(app.batches)
        if let request = batch.request {
            batch.execute(request, app: app, window: self, settings: app.settings)
            batch.expanded = Set(targets.filter { $0.id.hasSuffix("0002") }.map(\.id))
        }
    }
}
#endif

struct BatchHeader: View {
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let batch = window.batch
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            Text(L("ui-batch")).font(Font(theme.font(.title)))
            Text(L("ui-batch-selected", ["count": String(batch.checked.count)]))
            Text(L("ui-batch-hint")).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button(L("ui-batch-exit")) { batch.reset() }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                .keyboardShortcut(.cancelAction)
            Mark(text: "Esc").accessibilityHidden(true)
        }
        .font(Font(theme.font(.body)))
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
    }
}

struct BatchSelection: View {
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(HostsStore.self) private var hosts
    @Environment(\.dockControls) private var controls

    var body: some View {
        let batch = window.batch
        let theme = settings.theme
        let targets = hosts.commandTargets().filter { batch.checked.contains($0.id) }
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                Text(L("ui-batch-selected", ["count": String(targets.count)])).font(Font(theme.font(.title)))
                Spacer()
                controls
            }
            PanelHeader {
                Text(L("ui-batch-targets", ["count": String(targets.count)]))
                Spacer()
                Button(L("ui-batch-clear")) { batch.checked = [] }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
            }
            ScrollView {
                BatchHosts(targets: targets, confirming: false)
                Text(L("ui-batch-limit")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .padding(.horizontal, theme.spacing(2))
        }
        .onChange(of: targets.map(\.id)) { _, ids in batch.checked.formIntersection(ids) }
    }
}

private struct BatchHosts: View {
    let targets: [BatchTarget]
    let confirming: Bool
    @Environment(HostsStore.self) private var hosts
    var timedOut: [String] = []
    @Environment(SettingsStore.self) private var settings

    private func detail(_ target: BatchTarget) -> String {
        guard !confirming, let row = hosts.hosts.row(id: target.id) else { return target.address }
        return [row.user, row.group].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var body: some View {
        let theme = settings.theme
        LazyVStack(spacing: 0) {
            ForEach(targets, id: \.id) { target in
                HStack(spacing: theme.spacing(1)) {
                    Circle().fill(target.connected ? theme.color(.statusOk) : .clear)
                        .overlay(Circle().stroke(theme.color(target.connected ? .statusOk : .border)))
                        .frame(width: theme.spacing(1), height: theme.spacing(1))
                    Text(target.name)
                    if timedOut.contains(target.id) {
                        Text(L("ui-batch-timeout")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.statusWarn)).fixedSize()
                    }
                    if confirming && !target.connected {
                        Mark(text: L("ui-batch-first")).fixedSize()
                    }
                    Spacer(minLength: 0)
                    Text(detail(target)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                        .truncationMode(.middle)
                }
                .font(Font(theme.font(.body))).lineLimit(1)
                .frame(height: CGFloat(theme.metrics.h32))
                .rokanTooltip(target.address, when: detail(target) == target.address ? .truncated : .always)
            }
        }
    }
}

struct BatchConfirmation: View {
    let request: BatchRequest
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let count = String(request.targets.count)
        ConfirmDialog(
            title: L("ui-batch-confirm", ["count": count]), description: L("ui-batch-note"),
            action: L("ui-batch-execute"), danger: true, width: .destination, identifier: "batch-confirm",
            detail: AnyView(VStack(alignment: .leading, spacing: theme.spacing(2)) {
                ScrollView {
                    Text(verbatim: request.command).font(Font(theme.font(.mono))).textSelection(.enabled)
                        .padding(theme.spacing(1)).frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(height: CGFloat(theme.metrics.h36) * CGFloat(min(4, request.command.components(separatedBy: "\n").count)))
                .background(theme.color(.terminal), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                Text(L("ui-batch-targets", ["count": count])).foregroundStyle(theme.color(.textSecondary))
                ScrollView { BatchHosts(targets: request.targets, confirming: true, timedOut: request.timedOut) }
                    .frame(height: CGFloat(theme.metrics.h32) * CGFloat(min(8, request.targets.count)))
            }),
            cancel: { window.batch.request = nil },
            confirm: { window.batch.execute(request, app: app, window: window, settings: settings) }
        )
    }
}

struct BatchBar: View {
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let batch = window.batch
        let theme = settings.theme
        let args = ["count": String(batch.checked.count)]
        let ready = app.ready(batch)
        HStack(spacing: theme.spacing(1)) {
            Text(L("ui-batch-targets", args) + " ›").fixedSize().foregroundStyle(theme.color(.textSecondary))
            CommandField(text: batch.command, placeholder: L("ui-batch-command"), identifier: "batch-command", focusOnAppear: true, mono: true, borderless: true, lines: 4) {
                batch.command = $0
            } command: { selector in
                guard selector == #selector(NSResponder.insertNewline(_:)) else { return false }
                if ready && CommandBar.submits(on: NSApp.currentEvent) { batch.confirm(app.batches) }
                return true
            }
            QuickMenu(groups: settings.quickGroups) { batch.command = $0.command }
            Button { batch.confirm(app.batches) } label: {
                Label(L("ui-batch-run", args), icon: .lightning)
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
            .disabled(!ready)
            .accessibilityIdentifier("batch-run")
        }
        .font(Font(theme.font(.body)))
        .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(0)).frame(minHeight: CGFloat(theme.metrics.h40))
    }
}

private extension AppModel {
    func ready(_ batch: BatchState) -> Bool {
        _ = batchRuns
        return batches.ready(hosts: UInt32(batch.checked.count), command: batch.command)
    }
}

struct BatchResults: View {
    @Environment(\.dockControls) private var controls
    @Environment(\.dockMover) private var mover
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var pasteboard

    private var theme: Theme { settings.theme }
    private var batch: BatchState { window.batch }

    var body: some View {
        if let run = app.batchRuns.first(where: { $0.id == batch.run }) ?? app.batchRuns.first {
            VStack(spacing: 0) {
                header(run)
                ScrollViewReader { scroll in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 0) {
                            ForEach(run.rows, id: \.target.id) { row in
                                result(row, run: run, scroll: scroll)
                            }
                        }
                        .overlayScrollers()
                    }
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("batch-results-panel")
        }
    }

    private func header(_ run: BatchRun) -> some View {
        PanelHeader {
            Text(L("ui-batch-results")).font(Font(theme.font(.body, weight: .semibold))).fixedSize()
            RokanMenu(title: L("ui-batch-history"), indicator: true) {
                if let mover, let log = mover.model.panels(in: mover.dock).first(where: { $0.id == "overview-bottom" }) {
                    MenuEntry(title: log.title, icon: log.icon) { Task { await mover.model.select(log.id) } }
                    MenuEntry.separator
                }
                for item in app.batchRuns {
                    MenuEntry.choice(title: "#\(item.id)  \(item.command)", checked: run.id == item.id) { batch.select(item.id) }
                }
            } label: {
                Text(run.command).font(Font(theme.font(.mono))).lineLimit(1).truncationMode(.middle)
            }
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h24))
            .background(theme.color(.field), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            .accessibilityLabel(L("ui-batch-history"))
            Text(run.summary).lineLimit(1).foregroundStyle(theme.color(.textSecondary))
            Spacer(minLength: 0)
            Button {
                batch.ask { try app.batches.retry(run: run.id) }
            } label: { Label(L("ui-batch-retry"), icon: .arrowClockwise) }
            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).disabled(!run.rows.contains(where: \.failed))
            Button {
                pasteboard.copy(app.batches.transcript(run: run.id))
            } label: { Label(L("ui-batch-copy"), icon: .copy) }
            .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
            controls
        }
    }

    private func result(_ row: BatchRow, run: BatchRun, scroll: ScrollViewProxy) -> some View {
        let id = row.target.id
        let open = batch.expanded.contains(id)
        let color: ThemeColorName = row.failed ? .statusAlert : row.status == .succeeded ? .statusOk : .textTertiary
        return VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                Button {
                    batch.expanded.formSymmetricDifference([id])
                } label: {
                    HStack(spacing: theme.spacing(1)) {
                        DisclosureCaret(open: open, size: CGFloat(theme.metrics.iconSmall))
                        if row.status == .running {
                            Spinner().frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
                        } else { Dot(style: .filled(color)) }
                        Text(row.target.name).frame(width: CGFloat(theme.metrics.h32) * 4, alignment: .leading)
                        Text(row.state).foregroundStyle(theme.color(row.failed ? .statusWarn : .text)).fixedSize().frame(minWidth: CGFloat(theme.metrics.h32) * 3, alignment: .leading)
                        Text(row.elapsed).numeric().frame(width: CGFloat(theme.metrics.h56), alignment: .trailing)
                        Text(row.preview).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textSecondary))
                        Spacer(minLength: 0)
                        if row.truncated { Text(L("ui-batch-truncated")).foregroundStyle(theme.color(.statusWarn)) }
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityIdentifier("batch-result-\(id)")
                .accessibilityValue(L(open ? "ui-group-collapse" : "ui-group-expand"))
                if row.status == .running {
                    Button(L("ui-forward-action-stop")) { app.batches.stop(run: run.id, host: id) }
                        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                }
            }
            .font(Font(theme.font(.body))).lineLimit(1)
            .padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h32))
            .background(theme.color(open ? .selectionRow : .background))
            Expansion(open: open, rows: 2, alignment: .leading) {
                let full = batch.full.contains(id)
                let output = app.batches.output(run: run.id, host: id, full: full)
                HStack(alignment: .top) {
                    Text(verbatim: output.text)
                        .font(Font(theme.font(.mono))).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    IconButton(icon: .copy, boxed: true, labelID: "ui-menu-copy", identifier: "batch-copy-\(id)") {
                        pasteboard.copy(app.batches.output(run: run.id, host: id, full: true).text)
                    }
                }
                .padding(theme.spacing(2))
                .background(theme.color(.terminal), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                .padding(.horizontal, theme.spacing(2))
                .padding(.vertical, theme.spacing(1))
                .modifier(ExpansionRow(index: 0))
                HStack(spacing: theme.spacing(2)) {
                    if let toggle = output.toggle {
                        Button(toggle) {
                            batch.full.formSymmetricDifference([id])
                        }
                        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                        .accessibilityIdentifier("batch-show-\(id)")
                    }
                    Text(L("ui-batch-output-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
                .padding(.horizontal, theme.spacing(2))
                .modifier(ExpansionRow(index: 1))
                .onChange(of: row.status, initial: true) {
                    if !full { scroll.scrollTo(id, anchor: .bottom) }
                }
            }
        }
    }
}
