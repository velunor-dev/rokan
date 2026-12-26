// A row of a folded group, or one that the filter hides, is not in the list yet when it is selected, and the list cannot
// scroll to a row it does not have. Such a group unfolds at once, without its height, and the scroll waits one turn for it.
// `jump` tells when the row that is already selected is asked for again.
import RokanCore
import RokanKit
import SwiftUI

struct ContainerTable: View {
    private var commands = ContainerCommands()
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var filter = 0
    @State private var hovered: String?
    @Binding var hidden: Set<Int>
    @State private var collapsed: Set<String> = []
    @State private var revealing = false
    @FocusState private var focus: String?

    private var theme: Theme { settings.theme }
    private var state: ContainersSnapshot { store.snapshot }
    private struct Group {
        let project: String?
        let containers: [ContainerRow]
    }

    private var groups: [Group] {
        state.groups.compactMap { group in
            let range = Int(group.offset)..<Int(group.offset + group.count)
            let rows = store.rows[range].filter { filter == 0 || $0.running == (filter == 1) }
            return rows.isEmpty ? nil : Group(project: group.project, containers: rows)
        }
    }
    private var images: [ImageRow] {
        store.images.filter { filter == 0 || ($0.disabledReason != nil) == (filter == 1) }
    }
    private var order: [String] {
        if filter == 0 && collapsed.isEmpty { return store.visibleIDs }
        return switch state.tab {
        case .containers: groups.filter { !collapsed.contains($0.project ?? "") }.flatMap { $0.containers.map(\.id) }
        case .images: images.map(\.rowId)
        default: store.visibleIDs
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            filterBar
            if state.loadingResources && store.visibleIDs.isEmpty {
                Spinner().padding(theme.spacing(3))
            } else {
                columns(Self.titles(state.tab), header: true)
                    .padding(.trailing, actionsWidth)
                    .background(theme.color(.toolbar))
                    .focusable()
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel(L("ui-columns"))
                    .accessibilityIdentifier("containers-header")
                    .rokanContextMenu(L("ui-columns")) {
                        let titles = Self.titles(state.tab)
                        for index in titles.indices.dropFirst() {
                            MenuEntry.choice(title: titles[index], checked: !hidden.contains(index), identifier: "containers-column-\(index)") {
                                if !hidden.insert(index).inserted { hidden.remove(index) }
                            }
                        }
                        MenuEntry(title: L("ui-columns-reset"), icon: .arrowCounterClockwise, identifier: "containers-columns-reset") { hidden.removeAll() }
                    }
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(spacing: 0) {
                            switch state.tab {
                            case .containers: containers
                            case .images: imageRows
                            case .volumes: volumeRows
                            case .networks: networkRows
                            }
                            if store.visibleIDs.isEmpty || (state.tab == .containers ? groups.isEmpty : order.isEmpty) {
                                if state.message.isEmpty {
                                    EmptyResults(page: "containers", filtered: filter != 0, detail: state.filters.dropFirst(filter).first?.title) {
                                        filter = 0
                                    }
                                } else {
                                    ErrorText(text: state.message).padding(theme.spacing(3))
                                }
                            }
                        }
                    }
                    .onMoveCommand { direction in
                        if let id = order.neighbour(of: store.selection ?? "", moving: direction, vertical: true) {
                            store.select(id)
                            proxy.scrollTo(id)
                            focus = id
                        }
                    }
                    .onChange(of: store.selection) { reveal(proxy) }
                    .onChange(of: store.jump) { reveal(proxy) }
                }
            }
            Spacer(minLength: 0)
        }
    }

    private func reveal(_ proxy: ScrollViewProxy) {
        guard let id = store.selection else { return }
        guard !order.contains(id) else { return proxy.scrollTo(id) }
        revealing = true
        if let item = store.selected { collapsed.remove(item.project ?? "") }
        if !order.contains(id) { filter = 0 }
        Task {
            proxy.scrollTo(id)
            revealing = false
        }
    }

    private var filterBar: some View {
        PanelHeader {
            if state.filters.isEmpty {
                Text(state.summary)
            } else {
                SegControl(labelID: "ui-panel-filter", choices: state.filters.enumerated().map { index, item in
                    Choice(value: index, title: item.title, identifier: "container-filter-\(index)", detail: item.count)
                }, selected: filter, size: .compact) { filter = $0 }
            }
            Spacer()
            if !state.note.isEmpty {
                Text(state.note).lineLimit(state.tab == .containers ? 1 : nil).rokanTooltip(state.tab == .images ? L("ui-tip-dangling") : "")
            }
        }.font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
    }

    static func titles(_ tab: RokanCore.Tab) -> [String] {
        switch tab {
        case .containers: [L("ui-container-name"), L("ui-container-image"), L("ui-container-status"), "CPU", L("ui-container-memory"),
                           L("ui-container-ports"), L("ui-container-uptime")]
        case .images: [L("ui-container-repo"), "ID", L("ui-container-size"), L("ui-container-created"), L("ui-container-use")]
        case .volumes: [L("ui-container-name"), L("ui-container-driver"), L("ui-container-mounted"), L("ui-container-size")]
        case .networks: [L("ui-container-name"), L("ui-container-driver"), L("ui-container-subnet"), L("ui-container-attached")]
        }
    }

    private var actionsWidth: CGFloat { CGFloat(theme.metrics.h28) * (state.tab == .containers ? 3 : 2) }

    private func columnWidth(_ index: Int) -> CGFloat? {
        guard state.tab == .containers else { return nil }
        let metrics = theme.metrics
        switch index {
        case 1: return CGFloat(metrics.h40 * 4)
        case 3: return CGFloat(metrics.progressWidth + metrics.h40) + theme.spacing(1)
        case 4, 6: return CGFloat(metrics.h40 * 2)
        default: return nil
        }
    }

    private func columns(_ values: [String], header: Bool = false, dot: DotState? = nil, mark: String? = nil, load: Double? = nil) -> some View {
        HStack(spacing: theme.spacing(1)) {
            ForEach(values.indices.filter { !hidden.contains($0) }, id: \.self) { index in
                let cpu = state.tab == .containers && index == 3
                let trailing = switch state.tab {
                case .containers: [3, 4, 6].contains(index)
                case .images: index == 2
                case .volumes: index == 3
                case .networks: false
                }
                let muted = header || (state.tab == .images && index == 1)
                HStack(spacing: theme.spacing(1)) {
                    if index == 0, let dot { StatusDot(state: dot) }
                    if cpu, let load {
                        Bar(fraction: load, color: .data, height: CGFloat(theme.metrics.progressHeight))
                            .frame(maxWidth: CGFloat(theme.metrics.progressWidth))
                    }
                    if index == 0, state.tab == .images, !header { Image(icon: .cube).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true) }
                    Text(values[index].isEmpty ? MonitorDisplay.dash : values[index])
                        .lineLimit(1).truncationMode(.middle).rokanTooltip(values[index], when: .truncated)
                        .frame(minWidth: cpu ? CGFloat(theme.metrics.h40) : nil, alignment: .trailing)
                        .layoutPriority(cpu ? 1 : 0)
                    if index == 0, let mark { Mark(text: mark).fixedSize().rokanTooltip(state.tab == .images ? L("ui-tip-dangling") : "") }
                }
                .frame(maxWidth: .infinity, alignment: trailing ? .trailing : .leading)
                .frame(width: columnWidth(index))
                .padding(.trailing, state.tab == .containers && index == 4 ? theme.spacing(1) : 0)
                .font(Font(theme.font(header ? .small : (index == 0 && state.tab == .containers) || (state.tab == .containers && index == 2) ? .body : .mono)))
                .foregroundStyle(theme.color(muted ? .textTertiary : .text))
            }
        }
        .padding(.leading, theme.spacing(2))
        .frame(height: CGFloat(header ? theme.metrics.h28 : theme.metrics.h32))
    }

    private func row<Actions: View>(_ id: String, _ values: [String], dot: DotState? = nil,
                                    mark: String? = nil, load: Double? = nil, persistent: Bool = false, @ViewBuilder actions: () -> Actions) -> some View {
        let selected = store.selection == id
        let show = persistent || selected || hovered == id || focus == id
        return HStack(spacing: 0) {
            Button { store.select(id) } label: {
                columns(values, dot: dot, mark: mark, load: load).contentShape(Rectangle())
            }
            .buttonStyle(.plain).focused($focus, equals: id)
            .accessibilityIdentifier("container-row-\(id)")
            .accessibilityAddTraits(selected ? .isSelected : [])
            HStack(spacing: 0, content: actions).frame(width: actionsWidth, alignment: .trailing)
                .rowActions(show)
        }
        .contentShape(Rectangle())
        .onHover { inside in
            if inside { hovered = id } else if hovered == id { hovered = nil }
        }
        .background(selected ? theme.color(.selectionRow) : .clear)
        .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
        .id(id)
    }

    private var containers: some View {
        ForEach(groups, id: \.project) { group in
            let key = group.project ?? ""
            PanelHeader(height: CGFloat(theme.metrics.h28)) {
                Button {
                    if !collapsed.insert(key).inserted { collapsed.remove(key) }
                } label: {
                    DisclosureCaret(open: !collapsed.contains(key), size: CGFloat(theme.metrics.iconSmall))
                    Text(group.project ?? L("ui-container-standalone")).rokanTooltip(key, when: .truncated)
                    if let project = state.projects.first(where: { $0.name == group.project }) {
                        Text(project.configFiles.joined(separator: ", ")).font(Font(theme.font(.small)))
                            .lineLimit(1).truncationMode(.middle).foregroundStyle(theme.color(.textTertiary))
                    }
                    Text(String(group.containers.count))
                }.buttonStyle(.plain)
                .accessibilityValue(L(collapsed.contains(key) ? "ui-group-expand" : "ui-group-collapse"))
                Spacer()
                if group.project != nil {
                    let issue = store.composeIssue(key)
                    RokanMenu(title: key) { commands.project(key) } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityLabel(L("ui-more")) }
                        .rowActions(hovered == key)
                        .disabled(issue != nil).rokanTooltip(issue ?? "")
                }
            }
            .background(theme.color(.panel))
            .onHover { inside in
                if inside { hovered = key } else if hovered == key { hovered = nil }
            }
            .rokanContextMenu(key) { if group.project != nil { commands.project(key) } }
            Expansion(open: !collapsed.contains(key), rows: revealing ? .max : group.containers.count, lazy: true) {
                ForEach(group.containers.indexed, id: \.element.id) { index, item in
                    let values = [item.name, item.image, item.status, item.load, item.memory, item.ports, item.uptime]
                    row(item.id, values, dot: item.running ? .ok : .offline, load: item.cpuShare, persistent: !item.running) {
                        if item.running {
                            ContainerActions(item: item)
                        } else {
                            Button { store.request(item.id, .start) } label: { Label(L("containers-start"), icon: .play) }
                                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                        }
                    }
                    .rokanContextMenu(item.name) { commands.options(item) }
                    .onDeleteCommand { store.request(item.id, .remove(volumes: false)) }
                    .modifier(ExpansionRow(index: index))
                }
            }
        }
    }

    private var imageRows: some View {
        ForEach(images, id: \.rowId) { entry in
            let image = entry.image
            let run = { store.present(.run, image: entry.reference) }
            row(entry.rowId, [entry.name, entry.shortId, entry.size, image.createdAt, entry.usage],
                mark: image.dangling ? L("ui-container-dangling") : nil) {
                IconButton(symbol: .plus, label: L("ui-container-run-image"), size: .inline) { run() }
                remove(entry.rowId, .removeImage, entry.disabledReason)
            }
            .rokanContextMenu(entry.name) {
                MenuEntry(title: L("ui-container-run-image"), icon: .plus) { run() }
                deleteEntry(entry.rowId, .removeImage, entry.disabledReason)
            }
        }
    }

    private var volumeRows: some View {
        ForEach(store.volumes, id: \.volume.name) { entry in
            let volume = entry.volume
            row(volume.name, [entry.name, volume.driver, entry.mounted, entry.size],
                mark: entry.anonymous ? L("ui-container-anonymous-mark") : nil) {
                remove(volume.name, .removeVolume, entry.disabledReason)
            }
            .rokanContextMenu(volume.name) {
                deleteEntry(volume.name, .removeVolume, entry.disabledReason)
            }
        }
    }

    private var networkRows: some View {
        ForEach(store.networks, id: \.network.id) { entry in
            let network = entry.network
            row(network.id, [network.name, network.driver, network.subnet, entry.attached],
                mark: entry.builtin ? L("ui-container-builtin") : nil) {
                remove(network.id, .removeNetwork, entry.disabledReason)
            }
            .rokanContextMenu(network.name) {
                deleteEntry(network.id, .removeNetwork, entry.disabledReason)
            }
        }
    }

    private func deleteEntry(_ id: String, _ action: ContainerAction, _ reason: String?) -> MenuEntry {
        resourceDelete(action: action, reason: reason).entry {
            store.request(id, action)
        }
    }

    private func remove(_ id: String, _ action: ContainerAction, _ reason: String?) -> some View {
        IconButton(symbol: .trash, label: reason ?? L("ui-delete"), size: .inline) { store.request(id, action) }
            .disabled(reason != nil).rokanTooltip(reason ?? L("ui-delete"))
    }
}

private extension ContainerMenuItem {
    func entry(_ action: @escaping @MainActor () -> Void) -> MenuEntry {
        MenuEntry(title: title, icon: icon, enabled: !disabled, danger: danger, hint: hint, action: action)
    }
}

@MainActor struct ContainerCommands: DynamicProperty {
    @Environment(ContainersStore.self) private var store
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var app
    @Environment(SessionsStore.self) private var sessions

    func project(_ name: String) -> [MenuEntry] {
        composeMenu(issue: store.composeIssue(name)).flatMap { option -> [MenuEntry] in
            let entry = option.entry {
                if case .request(let action) = option.command {
                    store.request(name, action)
                } else if let row = store.rows.first(where: { $0.project == name }) {
                    store.show(store.snapshot.connection, id: row.id)
                    store.console = .compose
                    Task { await window.showContainerConsole(settings: settings) }
                }
            }
            return option.separator ? [.separator, entry] : [entry]
        }
    }

    func enter(_ item: ContainerRow) {
        guard let job = store.enter(item.id) else { return }
        Task { if await store.finishEntry(job, sessions: sessions) { app.navigate(to: .terminal) } }
    }

    func logs(_ item: ContainerRow) {
        store.select(item.id)
        store.console = .logs
        if store.logs.ended != nil { store.setLogging(true) }
        Task { await window.showContainerConsole(settings: settings) }
    }

    func options(_ item: ContainerRow) -> [MenuEntry] {
        containerMenu(state: item.state).map { option in
            option.entry {
                switch option.command {
                case .logs: logs(item)
                case .enter: enter(item)
                case .request(let action): store.request(item.id, action)
                case .compose: break
                }
            }
        }
    }
}

struct ContainerActions: View {
    let item: ContainerRow
    var inspector = false
    private var commands = ContainerCommands()
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if !inspector { IconButton(symbol: .textAlignLeft, label: L("ui-container-logs"), size: .inline) { commands.logs(item) } }
        if item.running {
            IconButton(symbol: .terminalWindow, label: L("ui-container-enter"), size: .inline, help: L("ui-tip-container-enter")) { commands.enter(item) }
            if inspector {
                IconButton(symbol: .arrowClockwise, label: L("containers-restart"), size: .inline) { store.request(item.id, .restart) }
                IconButton(symbol: .stop, label: L("containers-stop"), size: .inline) { store.request(item.id, .stop) }
            }
        } else {
            IconButton(symbol: .play, label: L("containers-start"), size: .inline) { store.request(item.id, .start) }
        }
        RokanMenu(title: item.name) { commands.options(item) } label: { Image(icon: .dotsThree).glyph(CGFloat(settings.theme.metrics.iconSmall)).accessibilityLabel(L("ui-more")) }
            .frame(width: CGFloat(settings.theme.metrics.h28))
    }
}
