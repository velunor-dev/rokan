// Per-window search and shared AppKit command field. Capture the result and query and lock generations on
// activation so a refresh cannot redirect the action. Reject opens across a lock and apply completion only to
// the same query generation. A failed path open can invalidate cached file results. Command picks fill the bar
// without sending. Container result IDs split at the first colon into connection and container.
//
// Lazy rows must not reuse an action for a result at the same offset. Scroll by the same
// identity and center keyboard picks to keep them clear of the pinned section header.
//
// Rows follow the hosts and their readings while the panel is open. A refresh keeps the selected result by kind and
// identifier and leaves the scroll position alone.
//
// Leave marked text and composition commands to the input method. Treat focus requests as changes so remounting
// a field does not steal focus. Recovery input uses its own field editor. Block selection export to pasteboards,
// Services and drags as well as Copy and Cut, while still allowing paste.
//
// The command bars show up to four lines of a command, as the desktop's do. A text field reports the height of its
// whole text whatever maximumNumberOfLines says, unless it wraps, so the field takes its height from here instead.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable public final class HostSearch {
    public private(set) var query = ""
    public private(set) var results: [SearchResult] = []
    private(set) var error: String?
    var selected = 0
    private(set) var navigation = 0
    private(set) var requests = 0
    @ObservationIgnored private(set) var generation = 0

    public init() {}

    public private(set) var isOpen = false

    static func identifier(_ result: SearchResult) -> String {
        "search-result-\(result.id)"
    }

    func focus() {
        isOpen = true
        requests += 1
    }

    @MainActor enum Action: String {
        case terminal, create, forward, importer

        var title: String {
            switch self {
            case .terminal: L("ui-search-terminal")
            case .create: L("ui-host-new") + "…"
            case .forward: L("ui-forward-new") + "…"
            case .importer: L("ui-import-title") + "…"
            }
        }

        var shortcut: ShortcutAction? {
            switch self {
            case .terminal: .newLocalTerminal
            case .create: .newConnection
            case .forward, .importer: nil
            }
        }

        var symbol: Icon {
            switch self {
            case .terminal: .terminalWindow
            case .create: .plus
            case .forward: .arrowsLeftRight
            case .importer: .downloadSimple
            }
        }
    }

    var address: String { query.trimmingCharacters(in: .whitespacesAndNewlines) }
    var actions: [Action] {
        if address.isEmpty { return [.terminal, .create, .forward] }
        if results.isEmpty { return [.create, .importer] }
        return []
    }

    var selectedAction: Action? {
        let index = selected - results.count
        return actions.indices.contains(index) ? actions[index] : nil
    }

    func update(_ query: String, hosts: HostsStore, current: String? = nil) {
        isOpen = true
        self.query = query
        results = hosts.globalSearch(query, current: current)
        selected = 0
        navigation += 1
        error = nil
        generation += 1
    }

    func refresh(hosts: HostsStore, current: String?) {
        guard isOpen else { return }
        let next = hosts.globalSearch(query, current: current)
        guard next != results else { return }
        let (result, action) = (selectedResult, selectedAction)
        results = next
        if let result, let index = next.firstIndex(where: { $0.kind == result.kind && $0.id == result.id }) {
            selected = index
        } else if let action, let index = actions.firstIndex(of: action) {
            selected = next.count + index
        } else {
            selected = min(selected, max(next.count + actions.count - 1, 0))
        }
    }

    func move(down: Bool) {
        navigation += 1
        selected = min(max(selected + (down ? 1 : -1), 0), results.count + actions.count - 1)
    }

    var selectedResult: SearchResult? {
        results.indices.contains(selected) ? results[selected] : nil
    }

    func open(
        _ result: SearchResult, from start: Int, lock: UInt64, window: WindowState, app: AppModel, hosts: HostsStore,
        editor: EditorStore, settings: SettingsStore, files: FilesStore, sessions: SessionsStore, containers: ContainersStore? = nil
    ) async {
        guard app.lockGeneration == lock else { return }
        if generation == start { error = nil }
        let failure: String?
        switch result.kind {
        case .container:
            let parts = result.id.split(separator: ":", maxSplits: 1)
            guard parts.count == 2, let containers else { return }
            containers.show(String(parts[0]), id: String(parts[1]))
            app.navigate(to: .containers)
            failure = nil
        case .host: failure = await window.open(host: result.id, hosts: hosts, editor: editor, app: app)
        case .command, .quickCommand:
            app.navigate(to: .terminal)
            await window.fillCommandBar(result.name, settings: settings)
            failure = nil
        case .file, .folder:
            failure = await window.reveal(
                recent: result.id, files: files, sessions: sessions, hosts: hosts, editor: editor, app: app, settings: settings
            )
        }
        guard generation == start, app.lockGeneration == lock else { return }
        if let failure {
            error = failure
            if result.kind == .file || result.kind == .folder {
                results = replaceSearchFiles(results: results, files: files.search(query))
                selected = min(selected, max(results.count - 1, 0))
            }
        } else {
            clear()
        }
    }

    func create(window: WindowState, editor: EditorStore, app: AppModel) async {
        let (start, lock, host) = (generation, app.lockGeneration, address)
        let opened = await editor.open(id: nil, group: nil)
        guard start == generation, lock == app.lockGeneration else { return }
        if case .failure(let failure) = opened {
            error = failure.message
            return
        }
        if !host.isEmpty { editor.setText(field: .host, value: host) }
        clear()
        window.sheet = .editor
    }

    static func group(_ result: SearchResult) -> String {
        switch result.kind {
        case .host: result.current ? "ui-search-current" : "ui-search-hosts"
        case .container: "ui-nav-containers"
        case .command: "ui-search-commands"
        case .quickCommand: "ui-quick"
        case .file, .folder: "ui-search-files"
        }
    }

    static func sections(_ results: [SearchResult]) -> [Range<Int>] {
        var ranges: [Range<Int>] = []
        var start = 0
        for index in results.indices where index > 0 && group(results[index - 1]) != group(results[index]) {
            ranges.append(start..<index)
            start = index
        }
        if start < results.count { ranges.append(start..<results.count) }
        return ranges
    }

    static func fileDetail(_ result: SearchResult) -> String {
        let suffix = "/" + result.name
        guard result.detail.hasSuffix(suffix) else { return result.detail }
        let parent = result.detail.dropLast(result.name.count)
        guard let slash = parent.range(of: " · /") else { return String(parent) }
        let parts = parent[slash.upperBound...].split(separator: "/")
        guard parts.count > 3 else { return String(parent) }
        return String(parent[..<slash.upperBound]) + String(parts[0]) + "/…/" + parts.suffix(2).joined(separator: "/") + "/"
    }

    func clear() {
        isOpen = false
        query = ""
        results = []
        selected = 0
        error = nil
        generation += 1
    }
}

struct GlobalSearchField: View {
    var submit: (() -> Void)?
    private var panel: Bool { submit != nil }
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(HostsStore.self) private var hosts
    @Environment(SessionsStore.self) private var sessions
    @Environment(AppModel.self) private var model
    @Environment(MonitorStore.self) private var monitor: MonitorStore?

    private var current: String? {
        let active = MonitorDisplay.connection(of: sessions.focusedSession?.target)
        return model.page == .overview ? hosts.selected?.id ?? active : active
    }

    private func update(_ query: String) {
        window.hostSearch.update(query, hosts: hosts, current: current)
    }

    @State private var roomy = false

    var body: some View {
        let search = window.hostSearch
        let minimum = CGFloat(settings.theme.metrics.searchMaxWidth) * 0.6
        CommandField(
            text: panel ? search.query : "", placeholder: L("ui-global-search-placeholder"),
            identifier: panel ? "global-search-input" : "global-search",
            request: panel ? search.requests : 0, focusOnAppear: panel,
            shortcut: !panel && roomy ? settings.shortcut(.globalSearch).map(ShortcutsSection.keyCaps) ?? [] : [], icon: .magnifyingGlass, searchPanel: panel
        ) {
            if !panel || search.isOpen { update($0) }
        } command: { selector in
            guard !panel || search.isOpen else { return true }
            switch selector {
            case #selector(NSResponder.moveUp(_:)): search.move(down: false)
            case #selector(NSResponder.moveDown(_:)): search.move(down: true)
            case #selector(NSResponder.insertNewline(_:)): submit?()
            case #selector(NSResponder.cancelOperation(_:)): search.clear()
            default: return false
            }
            return true
        }
        .overlay {
            if !panel {
                Color.clear.contentShape(Rectangle()).onTapGesture { search.focus() }
            }
        }
        .onAppear {
            if panel && search.query.isEmpty { update("") }
        }
        .onChange(of: panel ? hosts.snapshot : nil) { search.refresh(hosts: hosts, current: current) }
        .onChange(of: panel ? monitor?.usage : nil) { search.refresh(hosts: hosts, current: current) }
        .onChange(of: panel ? monitor?.alerts : nil) { search.refresh(hosts: hosts, current: current) }
        .onChange(of: panel ? current : nil) { search.refresh(hosts: hosts, current: current) }
        .anchorPreference(key: SearchListKey.self, value: .bounds) { !panel && search.isOpen ? $0 : nil }
        .onGeometryChange(for: Bool.self) { $0.size.width > minimum + 0.5 } action: { roomy = $0 }
    }
}

struct SearchListKey: PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }

    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) {
        value = value ?? nextValue()
    }
}

struct SearchList: View {
    let field: CGRect
    let bounds: CGSize
    @Environment(\.popupPhase) private var phase
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(HostsStore.self) private var hosts
    @Environment(EditorStore.self) private var editor
    @Environment(ForwardsStore.self) private var forwards
    @Environment(ContainersStore.self) private var containers: ContainersStore?
    @Environment(FilesStore.self) private var files
    @Environment(SessionsStore.self) private var sessions
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let search = window.hostSearch
        let rowHeight = CGFloat(theme.metrics.h40)
        let inset = theme.spacing(1)
        let results = search.results
        let empty = results.isEmpty && !search.address.isEmpty
        let lines = results.count + search.actions.count + (empty ? 1 : 0) + (search.error == nil ? 0 : 1)
        let sections = HostSearch.sections(results)
        let headers = sections.count + (search.actions.isEmpty ? 0 : 1)
        let content = CGFloat(lines) * rowHeight + CGFloat(headers) * CGFloat(theme.metrics.h28)
        let width = min(theme.spacing(6) * 20, bounds.width)
        let x = min(max(0, field.midX - width / 2), bounds.width - width)
        let top = min(field.maxY + CGFloat(theme.metrics.h56), max(field.maxY, bounds.height - CGFloat(theme.metrics.h44) * 5))
        let height = min(content, CGFloat(theme.metrics.h40) * 10, max(0, bounds.height - top - CGFloat(theme.metrics.h48 + theme.metrics.h44)))
        ZStack(alignment: .topLeading) {
            Color.clear
                .contentShape(Rectangle())
                .onTapGesture { search.clear() }
                .background { Scrim(shown: phase == .identity, color: theme.color(.terminal)) }
                .accessibilityHidden(true)
            VStack(spacing: 0) {
                GlobalSearchField(submit: { activate(search.selectedResult, action: search.selectedAction) })
                divider
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0, pinnedViews: [.sectionHeaders]) {
                            if empty {
                                Text(L("ui-search-nothing", ["query": search.address]))
                                    .font(Font(theme.font(.body)))
                                    .foregroundStyle(theme.color(.textTertiary))
                                    .padding(.horizontal, theme.spacing(2))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .frame(height: rowHeight)
                                    .accessibilityIdentifier("search-empty")
                            }
                            ForEach(sections, id: \.lowerBound) { range in
                                Section {
                                    ForEach(range, id: \.self) { index in
                                        row(results[index], index: index).id(results[index].id)
                                    }
                                } header: {
                                    let group = HostSearch.group(results[range.lowerBound])
                                    header(group == "ui-search-hosts" && search.address.isEmpty ? "ui-search-ranked" : group, count: range.count)
                                }
                            }
                            if !search.actions.isEmpty {
                                Section {
                                    ForEach(Array(search.actions.enumerated()), id: \.element) { offset, action in
                                        let index = results.count + offset
                                        actionRow(action, index: index).id(action)
                                    }
                                } header: {
                                    header("ui-search-actions", count: search.actions.count)
                                }
                            }
                            if let error = search.error {
                                ErrorText(text: error)
                                    .lineLimit(1)
                                    .padding(.horizontal, theme.spacing(2))
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .frame(height: rowHeight)
                                    .accessibilityIdentifier("search-error")
                            }
                        }
                        .padding(.horizontal, inset)
                        .overlayScrollers()
                    }
                    .scrollIndicators(content > height ? .automatic : .never)
                    .onChange(of: search.navigation) {
                        if let result = search.selectedResult { proxy.scrollTo(result.id, anchor: .center) }
                        else if let action = search.selectedAction { proxy.scrollTo(action, anchor: .center) }
                    }
                }
                .frame(height: height)
                divider
                HStack(spacing: theme.spacing(2)) {
                    key("↩")
                    Text(instruction(search)).lineLimit(1).truncationMode(.middle)
                    if let result = search.selectedResult, result.kind == .file {
                        Button { activate(result, action: nil) } label: {
                            HStack(spacing: theme.spacing(1)) {
                                key("⌘↵")
                                Text(L("ui-search-reveal")).lineLimit(1)
                            }
                        }
                        .buttonStyle(.plain)
                        .keyboardShortcut(.return, modifiers: .command)
                        .accessibilityIdentifier("search-reveal")
                    }
                    Spacer()
                    key("↑")
                    key("↓")
                    Text(L("ui-search-select"))
                    key("Esc")
                    Text(L("ui-close"))
                }
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .padding(.horizontal, theme.spacing(3))
                .frame(height: CGFloat(theme.metrics.h40))
            }
            .frame(width: width)
            .floating()
            .modifier(PopupSurface(button: field, frame: CGRect(x: x, y: top, width: width, height: height), palette: true))
            .offset(x: x, y: top)
        }
        .frame(width: bounds.width, height: bounds.height, alignment: .topLeading)
    }

    private var divider: some View {
        settings.theme.color(.separator).frame(height: CGFloat(settings.theme.metrics.separator) / displayScale)
    }

    private func header(_ titleID: String, count: Int) -> some View {
        let theme = settings.theme
        return Text("\(L(titleID))  \(count)")
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textSecondary))
            .padding(.horizontal, theme.spacing(2))
            .frame(maxWidth: .infinity, alignment: .leading)
            .frame(height: CGFloat(theme.metrics.h28))
            .background(theme.color(.panelRaised))
            .accessibilityAddTraits(.isHeader)
            .accessibilityIdentifier("search-group-\(titleID)")
    }

    private func key(_ text: String) -> some View {
        let theme = settings.theme
        return Text(text).padding(.horizontal, theme.spacing(0))
            .frame(minWidth: CGFloat(theme.metrics.h20), minHeight: CGFloat(theme.metrics.h20))
            .background(theme.color(.control), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusMark)))
    }

    private func instruction(_ search: HostSearch) -> String {
        if let result = search.selectedResult {
            switch result.kind {
            case .host: return L(result.connected ? "ui-search-host-terminal" : "ui-search-connect", ["name": result.name])
            case .container: return L("ui-nav-containers")
            case .command, .quickCommand: return L("ui-search-fill")
            case .file, .folder: return "\(L("ui-search-open")) \(result.name)"
            }
        }
        if search.selectedAction == .create && !search.address.isEmpty {
            return L("ui-search-create", ["address": search.address])
        }
        return search.selectedAction?.title ?? ""
    }

    private func activate(_ result: SearchResult?, action: HostSearch.Action?) {
        let search = window.hostSearch
        guard search.isOpen else { return }
        if let result {
            let (start, lock) = (search.generation, model.lockGeneration)
            Task {
                await search.open(
                    result, from: start, lock: lock, window: window, app: model, hosts: hosts, editor: editor, settings: settings,
                    files: files, sessions: sessions, containers: containers
                )
            }
            return
        }
        switch action {
        case .terminal:
            model.navigate(to: .terminal)
            sessions.openLocal()
        case .create:
            let (start, lock) = (search.generation, model.lockGeneration)
            Task {
                guard start == search.generation, lock == model.lockGeneration else { return }
                await search.create(window: window, editor: editor, app: model)
            }
            return
        case .forward:
            model.navigate(to: .forwards)
            forwards.beginNew(origin: .page, connection: hosts.selected?.id)
        case .importer: window.openImporter(.sshConfig)
        case nil: return
        }
        search.clear()
    }

    private func actionRow(_ action: HostSearch.Action, index: Int) -> some View {
        let search = window.hostSearch
        return Button { activate(nil, action: action) } label: {
            HStack(spacing: settings.theme.spacing(2)) {
                Image(icon: action.symbol).glyph(CGFloat(settings.theme.metrics.icon)).accessibilityHidden(true)
                Text(action.title)
                if action == .create && !search.address.isEmpty {
                    Text(L("ui-search-address", ["address": search.address])).foregroundStyle(settings.theme.color(.textSecondary))
                } else if action == .importer {
                    Text("~/.ssh/config").foregroundStyle(settings.theme.color(.textSecondary))
                }
                Spacer(minLength: 0)
                if let keyAction = action.shortcut, let shortcut = settings.shortcut(keyAction) {
                    key(ShortcutsSection.keyCaps(shortcut).joined())
                }
            }
            .lineLimit(1)
            .modifier(SearchRow(index: index))
        }
        .buttonStyle(.plain)
        .accessibilityIdentifier("search-action-\(action.rawValue)")
    }

    private func detail(_ result: SearchResult) -> String {
        switch result.kind {
        case .file, .folder: return HostSearch.fileDetail(result)
        default: return result.detail
        }
    }

    private func row(_ result: SearchResult, index: Int) -> some View {
        let theme = settings.theme
        return Button { activate(result, action: nil) } label: {
            HStack(spacing: theme.spacing(2)) {
                switch result.kind {
                case .host:
                    Circle().fill(theme.color(result.connected ? .statusOk : .textTertiary))
                        .frame(width: theme.spacing(1), height: theme.spacing(1))
                case .container: Image(icon: .package).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                case .command: Image(icon: .clockCounterClockwise).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                case .quickCommand: Image(icon: .lightning).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                case .file, .folder:
                    let (symbol, kind, color) = FileNameCell.icon(result.kind == .file ? .file : .folder)
                    Image(icon: symbol).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(color)).accessibilityLabel(kind)
                }
                Text(result.name)
                    .bold(result.kind == .file || result.kind == .folder)
                    .foregroundStyle(theme.color(.textEmphasis)).layoutPriority(1)
                Text(detail(result)).foregroundStyle(theme.color(.textSecondary)).truncationMode(.middle)
                Spacer(minLength: 0)
                if let latency = result.latency {
                    Text("\(latency) ms").numeric().foregroundStyle(theme.color(latency >= 100 ? .statusWarn : .textSecondary))
                        .fixedSize()
                } else if result.kind == .host && !result.connected {
                    Text(result.lastUsed.isEmpty ? L("ui-host-never") : L("ui-host-last-connected", ["when": result.lastUsed]))
                        .foregroundStyle(theme.color(.textSecondary)).fixedSize()
                } else if !result.size.isEmpty {
                    Text(result.size).numeric().fixedSize()
                }
            }
            .lineLimit(1)
            .modifier(SearchRow(index: index))
        }
        .buttonStyle(.plain)
        .rokanTooltip([result.name, result.detail].joined(separator: "\n"), when: .truncated)
        .accessibilityIdentifier(HostSearch.identifier(result))
    }
}

private struct SearchRow: ViewModifier {
    let index: Int
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window

    func body(content: Content) -> some View {
        let theme = settings.theme
        let selected = window.hostSearch.selected == index
        content.font(Font(theme.font(.searchResult)))
            .padding(.horizontal, theme.spacing(2))
            .frame(height: CGFloat(theme.metrics.h40))
            .background(MenuHighlight(active: selected, fill: .selectionRow))
            .contentShape(Rectangle())
            .onHover { if $0 { window.hostSearch.selected = index } }
            .accessibilityAddTraits(selected ? .isSelected : [])
    }
}

struct CommandField: View {
    let text: String
    let placeholder: String
    let identifier: String
    var request = 0
    var focusOnAppear = false
    var locked = false
    var mono = false
    var sealed = false
    var shortcut: [String] = []
    var icon: Icon?
    var small = false
    var borderless = false
    var searchPanel = false
    var lines = 1
    var invalid = false
    var busy = false
    var note: String?
    var onEndEditing: (@MainActor () -> Void)?
    let change: @MainActor (String) -> Void
    var command: @MainActor (Selector) -> Bool = { _ in false }
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var editing = false

    var body: some View {
        let theme = settings.theme
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        let font = theme.font(searchPanel ? .searchInput : mono ? .mono : .body)
        let line = lines > 1 ? NSLayoutManager().defaultLineHeight(for: font) : 0
        let growth = line * CGFloat(text.split(maxSplits: lines - 1, omittingEmptySubsequences: false, whereSeparator: \.isNewline).count - 1)
        HStack(spacing: theme.spacing(2)) {
            if let icon {
                Image(icon: icon).glyph(CGFloat(searchPanel ? theme.metrics.searchInput : small ? theme.metrics.iconSmall : theme.metrics.icon))
                    .foregroundStyle(theme.color(.textTertiary))
                    .accessibilityHidden(true)
            }
            FieldView(
                text: text, placeholder: placeholder, identifier: identifier, request: request, focusOnAppear: focusOnAppear,
                locked: locked, sealed: sealed, multiline: lines > 1, font: font, color: theme.nsColor(.text),
                placeholderColor: theme.nsColor(.textTertiary), change: change, command: command, editing: {
                    editing = $0
                    if !$0 { onEndEditing?() }
                }
            )
            .fixedSize(horizontal: false, vertical: !sealed && lines == 1)
            .frame(height: lines > 1 ? line + growth : nil)
            .padding(.vertical, sealed ? theme.spacing(1) : 0)
            if busy {
                Spinner().frame(width: CGFloat(theme.metrics.iconSmall), height: CGFloat(theme.metrics.iconSmall))
            } else if let note {
                Text(note).font(Font(theme.font(.small))).numeric().foregroundStyle(theme.color(.textTertiary)).fixedSize()
                    .accessibilityIdentifier("\(identifier)-note")
            }
            if !shortcut.isEmpty {
                HStack(spacing: theme.spacing(1)) {
                    ForEach(shortcut.indices, id: \.self) { index in
                        Text(shortcut[index])
                            .padding(.horizontal, theme.spacing(0))
                            .frame(minWidth: CGFloat(theme.metrics.h20), minHeight: CGFloat(theme.metrics.h20))
                            .background(theme.color(.control), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusMark)))
                    }
                }
                .font(.system(size: CGFloat(theme.metrics.count)))
                .foregroundStyle(theme.color(.textSecondary))
                .fixedSize()
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(shortcut.joined())
                .accessibilityIdentifier("\(identifier)-shortcut")
            }
        }
        .padding(.horizontal, borderless ? 0 : theme.spacing(2))
        .frame(maxWidth: .infinity)
        .frame(height: sealed ? CGFloat(theme.metrics.h20) * 4 + theme.spacing(3) : CGFloat(searchPanel ? theme.metrics.h48 : small ? theme.metrics.h24 : theme.metrics.h32) + growth)
        .background(shape.fill(searchPanel || borderless ? Color.clear : theme.color(.field)))
        .overlay(
            shape.strokeBorder(
                searchPanel || borderless ? .clear : theme.color(invalid ? .statusWarn : editing ? .textTertiary : .border),
                lineWidth: invalid ? CGFloat(theme.metrics.accentLine) : CGFloat(theme.metrics.separator) / displayScale
            )
        )
    }
}

private struct FieldView: NSViewRepresentable {
    let text: String
    let placeholder: String
    let identifier: String
    let request: Int
    let focusOnAppear: Bool
    let locked: Bool
    let sealed: Bool
    let multiline: Bool
    let font: NSFont
    let color: NSColor
    let placeholderColor: NSColor
    let change: @MainActor (String) -> Void
    let command: @MainActor (Selector) -> Bool
    let editing: @MainActor (Bool) -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(request: request, change: change, command: command)
    }

    func makeNSView(context: Context) -> FocusingField {
        let field = sealed ? SealedField() : FocusingField()
        field.isBordered = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.usesSingleLineMode = !sealed && !multiline
        if multiline { field.setContentCompressionResistancePriority(.defaultLow, for: .vertical) }
        field.cell?.isScrollable = !sealed
        if sealed {
            field.cell?.wraps = true
            field.maximumNumberOfLines = 4
        }
        field.delegate = context.coordinator
        field.setAccessibilityIdentifier(identifier)
        field.editing = editing
        if focusOnAppear { field.claim() }
        return field
    }

    @Environment(\.popupPhase) private var phase

    func updateNSView(_ field: FocusingField, context: Context) {
        if phase == .didDisappear {
            field.abortEditing()
            field.isEditable = false
            return
        }
        let coordinator = context.coordinator
        coordinator.change = change
        coordinator.command = command
        field.editing = editing
        field.isEditable = !locked
        field.font = font
        field.textColor = color
        field.setAccessibilityLabel(placeholder)
        if field.placeholderString != placeholder || field.placeholderAttributedString == nil {
            field.placeholderAttributedString = NSAttributedString(
                string: placeholder, attributes: [.font: font, .foregroundColor: placeholderColor]
            )
        }
        if field.stringValue != text, (field.currentEditor() as? NSTextView)?.hasMarkedText() != true {
            field.stringValue = text
        }
        guard coordinator.request != request else { return }
        coordinator.request = request
        field.claim()
    }

    @MainActor final class Coordinator: NSObject, NSTextFieldDelegate {
        var request: Int
        var change: @MainActor (String) -> Void
        var command: @MainActor (Selector) -> Bool

        init(request: Int, change: @escaping @MainActor (String) -> Void, command: @escaping @MainActor (Selector) -> Bool) {
            self.request = request
            self.change = change
            self.command = command
        }

        func controlTextDidChange(_ notification: Notification) {
            guard let field = notification.object as? NSTextField else { return }
            change(field.stringValue)
        }

        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            command(selector)
        }
    }
}

final class SealedEditor: NSTextView {
    override func copy(_ sender: Any?) {}

    override func cut(_ sender: Any?) {}

    override func validateMenuItem(_ item: NSMenuItem) -> Bool {
        Self.allows(item.action) && super.validateMenuItem(item)
    }

    override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        Self.allows(item.action) && super.validateUserInterfaceItem(item)
    }

    override func writeSelection(to pboard: NSPasteboard, types: [NSPasteboard.PasteboardType]) -> Bool {
        false
    }

    override func writeSelection(to pboard: NSPasteboard, type: NSPasteboard.PasteboardType) -> Bool {
        false
    }

    override func dragSelection(with event: NSEvent, offset mouseOffset: NSSize, slideBack: Bool) -> Bool {
        false
    }

    override func menu(for event: NSEvent) -> NSMenu? {
        let menu = super.menu(for: event)
        for item in menu?.items ?? [] where item.action != #selector(paste(_:)) { menu?.removeItem(item) }
        return menu
    }

    private static func allows(_ action: Selector?) -> Bool {
        action != #selector(copy(_:)) && action != #selector(cut(_:))
    }
}

private final class SealedFieldCell: NSTextFieldCell {
    private let editor: SealedEditor = {
        let editor = SealedEditor()
        editor.isFieldEditor = true
        return editor
    }()

    override func fieldEditor(for controlView: NSView) -> NSTextView? {
        editor
    }
}

final class SealedField: FocusingField {
    override class var cellClass: AnyClass? {
        get { SealedFieldCell.self }
        set {}
    }
}
