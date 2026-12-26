// A countdown ticks independently of the list, page and output. Detach old table caches before
// a query of the same name can refer to a different host, plugin or version.
import AppKit
import Observation
import RokanCore
import UniformTypeIdentifiers

@MainActor @Observable public final class PluginsState {
    public internal(set) var pane: PluginsPane
    public internal(set) var page: PluginPage?
    public private(set) var draft: PluginDraft?
    public internal(set) var dialog: PluginDialog?
    public internal(set) var output = ManageStore.JobOutput()
    public var showsOutput = false
    private var tables: [String: PagedRows<PluginTableRow>] = [:]
    @ObservationIgnored private var icons: [String: NSImage] = [:]
    @ObservationIgnored private var language = currentLanguage()

    init(_ model: ManageModel) {
        pane = model.pluginsState()
    }

    func sync(_ store: ManageStore, old: ManageSnapshot, moved: Bool) {
        let model = store.model
        let state = store.snapshot
        let current = currentLanguage()
        let reload = moved || current != language
        language = current
        let previous = pane
        if reload || old.pluginsVersion != state.pluginsVersion || old.workVersion != state.workVersion {
            pane = model.pluginsState()
        }
        let switched = previous.selected != pane.selected
        let changed = switched || previous.task?.stream != pane.task?.stream || previous.task?.run != pane.task?.run
        if changed { showsOutput = false }
        if moved || old.pluginDialogVersion != state.pluginDialogVersion {
            dialog = model.pluginDialog()
            if draft?.ticket != dialog?.id {
                draft?.clear()
                if case .action(let form) = dialog { draft = PluginDraft(form, model: model) }
                else { draft = nil }
            }
        }
        if reload || switched || old.pluginPageVersion != state.pluginPageVersion {
            page = pane.selected == nil ? nil : model.pluginPage()
            var next: [String: PagedRows<PluginTableRow>] = [:]
            for case .table(let query, _, _, _, let count, let version, _, _) in page?.blocks ?? [] {
                if !reload, !switched, let cached = tables[query], cached.version == version {
                    next[query] = cached
                } else {
                    let rows = PagedRows<PluginTableRow>(version: version, count: count, size: 200, blocks: [], previous: nil) { offset, limit in
                        let block = model.pluginRows(query: query, offset: offset, limit: limit)
                        return (block.version, block.rows)
                    }
                    rows.store = store
                    next[query] = rows
                }
            }
            for (key, rows) in tables where rows !== next[key] { rows.store = nil }
            tables = next
        }
        if moved || changed || old.pluginOutputVersion != state.pluginOutputVersion {
            if let task = pane.task {
                output.read(model, source: .plugin, stream: task.stream, version: state.pluginOutputVersion)
            } else { output = ManageStore.JobOutput() }
        }
    }

    public func rows(_ query: String) -> PagedRows<PluginTableRow>? { tables[query] }

    public func icon(_ row: PluginRow) -> NSImage? {
        guard let svg = row.icon else { return nil }
        if let image = icons[row.id] { return image }
        let image = NSImage(data: Data(svg.utf8))
        image?.isTemplate = true
        icons[row.id] = image
        return image
    }
}

extension ManageStore: SnapshotModel {
    public func alertCount(for section: Section) -> Bool {
        snapshot.counts.first { $0.section == section }?.alert == true
    }

    @discardableResult public func selectPlugin(_ id: String?) -> ManageWork {
        started(model.selectPlugin(id: id))
    }

    @discardableResult public func runPlugin(_ id: String, _ command: PluginCommand) -> ManageWork {
        started(model.runPluginCommand(id: id, command: command))
    }

    public func refreshPlugins() { _ = started(model.refreshPlugins()) }

    public func dismissPluginTask(run: UInt64) { model.dismissPluginTask(run: run); updateSnapshot() }

    public func dismissPluginNotice() { model.dismissPluginNotice(); updateSnapshot() }

    @discardableResult public func openPluginFile(_ path: String) -> ManageWork {
        started(model.openPluginFile(path: path))
    }

    public func pickPluginFile(_ picker: any FilePicker) async {
        let current = generation
        if let path = await picker.pick(directory: false, types: [.gzip], showHidden: false), current == generation {
            await wait(openPluginFile(path))
        }
    }
}

extension PluginDialog: Identifiable {
    public var id: UInt64 {
        switch self {
        case .install(let confirm): confirm.ticket
        case .uninstall(let confirm): confirm.ticket
        case .files(let files): files.ticket
        case .refused(let ticket, _, _, _, _, _): ticket
        case .action(let form): form.ticket
        }
    }
}

extension ManageStore {
    public func answerPluginInstall(_ confirm: PluginConfirm, accept: Bool, ports: [UInt32]) {
        guard case .install(let current) = plugins.dialog, current.ticket == confirm.ticket, !accept || confirm.ready else { return }
        _ = started(model.answerPluginInstall(ticket: confirm.ticket, accept: accept, ports: ports))
    }

    public func answerPluginUninstall(_ confirm: PluginRemoval, accept: Bool, stop: Bool, packages: Bool, data: Bool) {
        guard case .uninstall(let current) = plugins.dialog, current.ticket == confirm.ticket else { return }
        _ = started(model.answerPluginUninstall(ticket: confirm.ticket, accept: accept, stopServices: stop, removePackages: packages, removeData: data))
    }

    public func closePluginDialog(_ dialog: PluginDialog) {
        guard plugins.dialog?.id == dialog.id else { return }
        switch dialog {
        case .install(let confirm):
            answerPluginInstall(confirm, accept: false, ports: [])
        case .uninstall(let confirm):
            answerPluginUninstall(confirm, accept: false, stop: false, packages: false, data: false)
        case .action(let form):
            model.closePluginForm(ticket: form.ticket)
            updateSnapshot()
        case .files, .refused:
            model.closePluginDialog(ticket: dialog.id)
            updateSnapshot()
        }
    }

    public func pluginFile(ticket: UInt64, index: UInt32) async -> String {
        let read = Task.detached { [model] in
            var data = Data()
            var offset: UInt64 = 0
            while !Task.isCancelled {
                let block = model.pluginFile(ticket: ticket, index: index, offset: offset, limit: 65536)
                if block.bytes.isEmpty { return String(decoding: data, as: UTF8.self) }
                data.append(block.bytes)
                offset = block.next
            }
            return ""
        }
        return await withTaskCancellationHandler { await read.value } onCancel: { read.cancel() }
    }

    @discardableResult public func requestPluginAction(_ action: String, row: String? = nil) -> ManageWork {
        started(model.requestPluginAction(action: action, row: row))
    }

    @discardableResult public func submitPluginForm(_ draft: PluginDraft) -> ManageWork? {
        guard plugins.draft === draft, case .action(let form) = plugins.dialog, form.ticket == draft.ticket,
              !form.busy, draft.issues.isEmpty else { return nil }
        return started(model.submitPluginForm(ticket: draft.ticket, inputs: draft.inputs))
    }

    public func pluginService(_ unit: String, _ action: ServiceAction) { _ = started(model.pluginService(unit: unit, action: action)) }
    public func openPluginPort(_ index: UInt32) { _ = started(model.openPluginPort(index: index)) }
    public func showPluginLog(_ index: UInt32) { _ = started(model.showPluginLog(index: index)) }

    public func cancelPluginRun(_ run: UInt64) { _ = started(model.cancelPluginRun(run: run)) }
}

@MainActor @Observable public final class PluginDraft {
    public let ticket: UInt64
    public let fields: [PluginField]
    public private(set) var issues: [PluginFieldIssue] = []
    private let model: ManageModel
    private var values: [String: String] = [:]
    private var toggles: [String: Bool] = [:]
    private var secrets: [String: SecretBuffer] = [:]
    private var edited: Set<String> = []
    private var left: Set<String> = []
    private var closed = false

    init(_ form: PluginForm, model: ManageModel) {
        self.model = model
        ticket = form.ticket
        fields = form.fields
        for field in fields {
            switch field.kind {
            case .secret: secrets[field.id] = SecretBuffer()
            case .bool: toggles[field.id] = field.on
            default: values[field.id] = field.text
            }
        }
        validate()
    }

    public func text(_ id: String) -> String { secrets[id]?.value ?? values[id] ?? "" }
    public func on(_ id: String) -> Bool { toggles[id] ?? false }

    fileprivate var inputs: [PluginInput] {
        fields.map { PluginInput(id: $0.id, text: text($0.id), on: on($0.id)) }
    }

    private func validate() { issues = model.checkPluginForm(ticket: ticket, inputs: inputs) }

    public func edit(_ id: String, text: String) {
        guard !closed else { return }
        if let secret = secrets[id] { secret.value = text } else { values[id] = text }
        edited.insert(id)
        validate()
    }

    public func edit(_ id: String, on: Bool) {
        guard !closed else { return }
        toggles[id] = on
        edited.insert(id)
        validate()
    }

    public func leave(_ id: String) {
        if edited.contains(id) { left.insert(id) }
    }

    public func error(_ id: String) -> String? {
        left.contains(id) ? issues.first { $0.id == id }?.message : nil
    }

    func clear() {
        closed = true
        for secret in secrets.values { secret.clear() }
        values.removeAll()
        toggles.removeAll()
    }
}
