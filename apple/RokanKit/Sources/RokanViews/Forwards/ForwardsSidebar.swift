// Forward filters share Rust's selection with the toolbar.
// Reopening the dock inserts SwiftUI focus items after AppKit built the window's key loop. Rebuild it once
// when the new sidebar has its final row frames.
import RokanCore
import RokanKit
import SwiftUI

extension ForwardKindView {
    @MainActor var about: String {
        switch self {
        case .local: L("ui-forward-about-local")
        case .remote: L("ui-forward-about-remote")
        case .dynamic: L("ui-forward-about-dynamic")
        }
    }
}

@MainActor struct ForwardsSidebarModel {
    struct Item: Equatable {
        enum Target: Equatable {
            case all
            case kind(ForwardKindView)
            case host(String)
        }

        @MainActor var help: String? {
            if case .kind(let kind) = target { return kind.about }
            return nil
        }

        var target: Target
        var title: String
        var count: Int
        var selected: Bool
        var running: Bool?

        var id: String {
            switch target {
            case .all: "forwards-scope-all"
            case .kind(.local): "forwards-kind-local"
            case .kind(.remote): "forwards-kind-remote"
            case .kind(.dynamic): "forwards-kind-dynamic"
            case .host(let connection): "forwards-host-\(connection)"
            }
        }

        var icon: Icon? {
            switch target {
            case .all: .textAlignLeft
            case .kind, .host: nil
            }
        }
    }

    let forwards: ForwardsStore

    var all: Item {
        let snapshot = forwards.snapshot
        let filter = snapshot.filter
        return Item(target: .all, title: L("ui-forwards-all"), count: Int(snapshot.total), selected: filter.kind == nil && filter.connection == nil)
    }

    var kinds: [Item] {
        let snapshot = forwards.snapshot
        return [
            (ForwardKindView.local, "-L  " + L("ui-forward-kind-local"), snapshot.local),
            (.remote, "-R  " + L("ui-forward-kind-remote"), snapshot.remote),
            (.dynamic, "-D  " + L("ui-forward-kind-dynamic"), snapshot.dynamic),
        ].map { Item(target: .kind($0.0), title: $0.1, count: Int($0.2), selected: snapshot.filter.kind == $0.0) }
    }

    var hosts: [Item] {
        let snapshot = forwards.snapshot
        return snapshot.hosts.map {
            Item(
                target: .host($0.connection), title: $0.name, count: Int($0.count), selected: snapshot.filter.connection == $0.connection,
                running: $0.running
            )
        }
    }

    func pick(_ target: Item.Target) {
        switch target {
        case .all: change { $0.kind = nil; $0.connection = nil }
        case .kind(let kind): pick(kind: kind)
        case .host(let connection): pick(host: connection)
        }
    }

    func search(_ query: String) {
        change { $0.query = query }
    }

    func pick(kind: ForwardKindView) {
        change { $0.kind = $0.kind == kind ? nil : kind }
    }

    func pick(host: String) {
        change { $0.connection = $0.connection == host ? nil : host }
    }

    private func change(_ edit: (inout ForwardFilter) -> Void) {
        var filter = forwards.snapshot.filter
        edit(&filter)
        forwards.setFilter(filter)
    }
}

struct ForwardsSidebar: View {
    @Environment(ForwardsStore.self) private var forwards
    @Environment(SettingsStore.self) private var settings

    @Environment(\.dockControls) private var dockControls
    private var model: ForwardsSidebarModel { ForwardsSidebarModel(forwards: forwards) }

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            PanelHeader(height: CGFloat(theme.metrics.h44)) {
                TextInput("ui-forwards-filter", text: Binding(get: { forwards.snapshot.filter.query }, set: model.search),
                          identifier: "forwards-filter", placeholder: L("ui-forwards-filter"), showsLabel: false)
                dockControls
            }.dockMoves()
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    row(model.all)
                    filters
                }
                .overlayScrollers(fade: .background)
            }
            .scrollIndicators(.automatic)
            .background(SidebarKeyLoop())
            .padding(theme.spacing(1))
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    private var filters: some View {
        VStack(alignment: .leading, spacing: 0) {
            SectionTitle(titleID: "ui-forwards-sidebar-kinds")
            ForEach(model.kinds, id: \.id) { item in
                row(item)
            }
            let hosts = model.hosts
            if !hosts.isEmpty {
                SectionTitle(titleID: "ui-forwards-sidebar-hosts")
                ForEach(hosts, id: \.id) { item in
                    row(item)
                }
            }
        }
    }

    private func row(_ item: ForwardsSidebarModel.Item) -> some View {
        SidebarItem(
            title: item.title, identifier: item.id, selected: item.selected,
            count: SidebarModel.count(UInt32(item.count)), help: item.help
        ) {
            if let name = item.icon {
                icon(name)
            } else if let running = item.running {
                Dot(style: running ? .filled(.statusOk) : .hollow(.textTertiary))
            }
        } action: {
            model.pick(item.target)
        }
    }

    private func icon(_ name: Icon) -> some View {
        Image(icon: name).resizable().scaledToFit().foregroundStyle(settings.theme.color(.textSecondary)).accessibilityHidden(true)
    }
}

private struct SidebarKeyLoop: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView { Probe() }
    func updateNSView(_ view: NSView, context: Context) {}

    private final class Probe: NSView {
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard window != nil else { return }
            DispatchQueue.main.async { [weak self] in
                self?.window?.recalculateKeyViewLoop()
            }
        }
    }
}
