import RokanCore
import RokanKit
import SwiftUI

struct ContainerInspector: View {
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(ForwardsStore.self) private var forwards
    @Environment(\.dockControls) private var dockControls
    @Environment(\.pasteboard) private var clipboard
    private var theme: Theme { settings.theme }
    private var state: ContainersSnapshot { store.snapshot }

    var body: some View {
        let details = state.details.flatMap { $0.id == store.selection ? $0 : nil }
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                if let item = store.selected {
                    StatusDot(state: item.running ? .ok : .offline)
                    Text(item.name).font(Font(theme.font(.title)))
                    Spacer(minLength: 0)
                    ContainerActions(item: item, inspector: true)
                } else {
                    Image(icon: state.tab == .images ? .cube : state.tab == .volumes ? .folder : .network).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                    Text(resourceName).font(Font(theme.font(.mono))).lineLimit(1).truncationMode(.middle).rokanTooltip(resourceName, when: .truncated)
                    if state.tab == .images, let image, image.image.dangling {
                        Text(image.shortId).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textTertiary)).rokanTooltip(image.image.id, when: image.shortId == image.image.id ? .truncated : .always)
                    }
                    Spacer(minLength: 0)
                    if state.tab == .images, let image {
                        RokanMenu {
                            MenuEntry(title: L("ui-delete") + "…", icon: .trash, enabled: image.disabledReason == nil, danger: true,
                                      identifier: "container-image-delete", hint: image.disabledReason) {
                                store.request(image.rowId, .removeImage)
                            }
                        } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more")) }
                        .accessibilityIdentifier("container-image-more")
                    } else if state.tab == .volumes, let volume {
                        deletion(.removeVolume, "containers-remove-volume", volume.disabledReason)
                    } else if state.tab == .networks, let network {
                        deletion(.removeNetwork, "containers-remove-network", network.disabledReason)
                    }
                }
                dockControls
            }.dockMoves()
            ScrollView {
                VStack(spacing: 0) {
                    switch state.tab {
                    case .containers:
                        if let item = store.selected { container(item, details: details) }
                    case .images:
                        if let entry = image { imageDetails(entry) }
                    case .volumes:
                        if let entry = volume {
                            disabledReason(entry.disabledReason)
                            DetailGroup(title: L("ui-container-details")) {
                                line(L("ui-container-driver"), entry.volume.driver)
                                line(L("ui-container-size"), entry.size)
                                line(L("ui-container-created"), entry.volume.createdAt)
                                line(L("ui-container-location"), entry.volume.mountpoint)
                                if let project = entry.volume.project { line(L("ui-container-project"), project) }
                            }
                            attached(entry.mounts, title: L("ui-container-mounted"))
                        }
                    case .networks:
                        if let entry = network {
                            disabledReason(entry.disabledReason)
                            DetailGroup(title: L("ui-container-details")) {
                                line(L("ui-container-driver"), entry.network.driver)
                                line(L("ui-container-subnet"), entry.network.subnet)
                                line(L("ui-container-gateway"), entry.network.gateway)
                                line(L("ui-container-scope"), entry.network.scope)
                                if let project = entry.network.project { line(L("ui-container-project"), project) }
                                line("ID", entry.shortId).rokanTooltip(entry.network.id, when: entry.shortId == entry.network.id ? .truncated : .always)
                            }
                            attached(entry.addresses, title: L("ui-container-attached"))
                        }
                    }
                }
                .overlayScrollers(fade: .panel)
            }
        }
    }

    private var image: ImageRow? { store.images.first { $0.rowId == store.selection } }
    private var volume: VolumeRow? { store.volumes.first { $0.volume.name == store.selection } }
    private var network: NetworkRow? { store.networks.first { $0.network.id == store.selection } }
    private var resourceName: String {
        switch state.tab {
        case .images: image?.name ?? ""
        case .volumes: volume?.volume.name ?? ""
        case .networks: network?.network.name ?? ""
        case .containers: ""
        }
    }

    private func line(_ title: String, _ value: String, mono: Bool = true) -> some View {
        KeyValueLine(title: title, value: value.isEmpty ? MonitorDisplay.dash : value, mono: mono, identifier: "container-detail-\(title)")
            .padding(.horizontal, theme.spacing(2))
    }

    private func resource(_ label: String, _ value: String, fraction: Double?) -> some View {
        line(label, value).background(alignment: .leading) {
            if let fraction {
                GeometryReader { proxy in
                    theme.color(.selectionRow).frame(width: proxy.size.width * fraction)
                }
            }
        }
    }

    private func update(_ item: ContainerRow) -> some View {
        Button { store.present(.pull, image: item.image) } label: { Label(L("ui-container-update"), icon: .arrowLineDown) }
    }

    @ViewBuilder private func container(_ item: ContainerRow, details: ContainerDetails?) -> some View {
        HStack(spacing: theme.spacing(1)) {
            if let port = details?.forward {
                Button {
                    forwards.beginFromContainer(connection: state.connection, name: item.name, port: port)
                } label: { Label(L("ui-container-forward") + " " + port.hostPort, icon: .arrowsLeftRight) }.rokanTooltip(L("ui-tip-container-forward"))
            }
            update(item)
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        .padding(theme.spacing(2))
        DetailGroup(title: L("ui-container-resources"), meta: item.memoryLimit.isEmpty ? nil : L("ui-container-limit") + " " + item.memoryLimit) {
            resource("CPU", item.cpu, fraction: item.cpuShare)
            resource(L("ui-container-memory"), item.memoryUsage, fraction: item.memoryShare)
        }
        DetailGroup(title: L("ui-container-details")) {
            line(L("ui-container-image"), item.image)
            line("ID", item.shortId).rokanTooltip(item.id, when: item.shortId == item.id ? .truncated : .always)
            if let details {
                line(L("ui-container-image-created"), details.imageCreated)
                line(L("ui-container-command"), details.command)
                line(L("ui-container-ports"), details.ports)
                line(L("ui-container-restart"), details.restart, mono: false)
                line(L("ui-container-health"), details.health, mono: false).rokanTooltip(L("ui-tip-health"))
                line(L("ui-container-restarts"), String(details.restartCount))
                ForEach(details.networks.keys.sorted(), id: \.self) { name in
                    line(L("ui-monitor-network"), name)
                    line(L("ui-container-ip"), details.networks[name] ?? "")
                }
            } else if !state.message.isEmpty {
                ListRow(text: state.message)
            }
        }
        if let details {
            DetailGroup(title: L("ui-container-mounts"), meta: String(details.mounts.count)) { ContainerMounts(mounts: details.mounts) }
        }
        DetailGroup(title: L("ui-panel-activity"), meta: String(state.activity.count)) {
            if state.activity.isEmpty { ListRow(text: MonitorDisplay.dash) }
            ForEach(Array(state.activity.enumerated()), id: \.offset) { _, event in
                let date = displayDate(seconds: Int64(event.at / 1000), style: .collected)
                HStack(spacing: theme.spacing(2)) {
                    Text(date.prefix(5))
                    if !event.success { Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall)).foregroundStyle(theme.color(.statusWarn)).accessibilityLabel(L("ui-failed")) }
                    Text(event.action).font(Font(theme.font(.body, weight: .semibold))).foregroundStyle(theme.color(.text))
                    Spacer()
                    Text(date.suffix(5))
                }
                .font(Font(theme.font(.small))).numeric().foregroundStyle(theme.color(.textSecondary))
                .frame(height: CGFloat(theme.metrics.h28)).padding(.horizontal, theme.spacing(2))
                .accessibilityElement(children: .combine).rokanTooltip(event.target, when: .truncated)
            }
        }
    }

    @ViewBuilder private func imageDetails(_ entry: ImageRow) -> some View {
        let image = entry.image
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            ViewThatFits(in: .horizontal) {
                imageActions(entry).fixedSize()
                imageActions(entry, compact: true).fixedSize()
                imageActions(entry).labelStyle(.iconOnly)
            }
            if let reason = entry.disabledReason {
                Text(reason).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(theme.spacing(2))
        DetailGroup(title: L("ui-container-details")) {
            line("ID", "sha256:" + entry.shortId).rokanTooltip(image.id, when: "sha256:" + entry.shortId == image.id ? .truncated : .always)
            line(L("ui-container-size"), entry.size)
            line(L("ui-container-created"), image.createdAt)
            line(L("ui-container-architecture"), image.architecture)
            line(L("ui-container-layers"), image.layers.map(String.init) ?? "")
            line(L("ui-container-default-command"), image.command)
            line(L("ui-container-workdir"), image.workdir)
        }
        attached(Dictionary(uniqueKeysWithValues: Set(store.imageUsers).map { ($0, "") }), title: L("ui-container-users"))
    }

    private func imageActions(_ entry: ImageRow, compact: Bool = false) -> some View {
        HStack(spacing: theme.spacing(1)) {
            Button {
                store.present(.run, image: entry.reference)
            } label: { Label(L(compact ? "containers-run" : "ui-container-run-image"), icon: .plus) }
            .accessibilityIdentifier("container-image-create")
            if !entry.image.dangling {
                Button {
                    store.present(.pull, image: entry.name)
                } label: { Label(L(compact ? "containers-pull" : "ui-container-new-version"), icon: .arrowLineDown) }
                .accessibilityIdentifier("container-image-pull").rokanTooltip(L("ui-tip-image-update"))
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
    }

    @ViewBuilder private func deletion(_ action: ContainerAction, _ label: String, _ reason: String?) -> some View {
        IconButton(symbol: .trash, label: L(label)) { if let id = store.selection { store.request(id, action) } }
            .disabled(reason != nil).rokanTooltip(reason ?? L(label))
        RokanMenu {
            MenuEntry(title: L("ui-menu-copy"), icon: .copy) { clipboard.copy(resourceName) }
        } label: { Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.icon)).accessibilityLabel(L("ui-more")) }
    }

    @ViewBuilder private func disabledReason(_ reason: String?) -> some View {
        if let reason {
            Text(reason).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, theme.spacing(3)).padding(.vertical, theme.spacing(2))
        }
    }

    private func attached(_ values: [String: String], title: String) -> some View {
        DetailGroup(title: title, meta: String(values.count)) {
            if values.isEmpty { ListRow(text: L("ui-container-no-users")) }
            ForEach(values.keys.sorted(), id: \.self) { name in
                let item = store.rows.first { $0.name == name }
                let status = item.map { L($0.running ? "ui-forwards-scope-running" : "ui-forwards-scope-stopped") }
                Button {
                    if let item { store.show(state.connection, id: item.id) }
                } label: {
                    ListRow(state: item?.running == true ? .ok : .offline, text: name, meta: state.tab == .images ? status : values[name])
                }.buttonStyle(.plain).disabled(item == nil)
            }
        }
    }
}

struct ContainerMounts: View {
    let mounts: [Mount]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        if mounts.isEmpty { ListRow(text: MonitorDisplay.dash) }
        ForEach(mounts, id: \.destination) { item in
            let value = item.source + " → " + item.destination
            let theme = settings.theme
            let kind = L(item.kind == "volume" ? "ui-container-volume" : "ui-container-folder") + (item.readOnly ? " · ro" : "")
            HStack(spacing: theme.spacing(1)) {
                Text(verbatim: item.source)
                Text("→").fixedSize()
                Text(verbatim: item.destination)
                Spacer(minLength: 0)
                Text(kind).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).fixedSize()
            }
            .font(Font(theme.font(.mono))).lineLimit(1).truncationMode(.middle)
            .padding(.horizontal, theme.spacing(2)).frame(minHeight: CGFloat(theme.metrics.h28))
            .rokanTooltip(value, when: .truncated).textSelection(.enabled)
            .accessibilityElement(children: .combine).accessibilityLabel(value + " · " + kind)
        }
    }
}
