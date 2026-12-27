// Forwards page and actions shared by the table and detail. Shell presents the editor outside the centre so a
// maximized dock cannot hide it. Reserve the larger of retained columns and the full toolbar before collapsing
// docks.
//
// Check actions against Rust's menu in the originating listing. Recheck start and stop after the task hop and
// delete after confirmation, since the row or its available actions may have changed.
import RokanCore
import RokanKit
import SwiftUI

@MainActor struct ForwardsPageModel {
    enum Content: Equatable {
        case loading, empty, noMatch, table
    }

    let forwards: ForwardsStore
    let window: WindowState
    let confirmer: any Confirmer

    var content: Content {
        let snapshot = forwards.snapshot
        if snapshot.loading { return .loading }
        if snapshot.total == 0 { return .empty }
        return snapshot.rows.isEmpty ? .noMatch : .table
    }

    var chips: [(scope: ForwardScope, count: Int, selected: Bool)] {
        let snapshot = forwards.snapshot
        let chips = snapshot.chips
        return [(ForwardScope.all, chips.all), (.running, chips.running), (.stopped, chips.stopped), (.failed, chips.failed)].map {
            (scope: $0.0, count: Int($0.1), selected: snapshot.filter.scope == $0.0)
        }
    }

    var canStopAll: Bool { forwards.snapshot.active > 0 }

    var runningCount: Int { Int(forwards.snapshot.running) }

    var error: String? { window.forwardsStatus.error ?? forwards.snapshot.refreshError }

    func choose(_ scope: ForwardScope) {
        var filter = forwards.snapshot.filter
        filter.scope = scope
        forwards.setFilter(filter)
    }

    func newForward() {
        forwards.beginNew(origin: .page, connection: forwards.snapshot.newConnection)
    }

    var canStartAll: Bool { forwards.snapshot.startable > 0 }

    func startAll() async {
        let pick = window.forwardsStatus.start()
        window.forwardsStatus.finish(pick, error: await forwards.startAll().message)
    }

    func stopAll() async {
        let confirmation = Confirmation(
            title: L("ui-forwards-stop-all-confirm"), message: forwards.snapshot.stopAllNote, action: L("ui-forwards-stop-all"),
            cancel: L("ui-cancel"), identifier: "forwards-stop-all"
        )
        guard await confirmer.confirm(confirmation) else { return }
        await forwards.stopAll()
    }

    func clearFilter() {
        forwards.setFilter(ForwardFilter(query: "", scope: .all, kind: nil, connection: nil))
    }

    var detailRow: ForwardRow? {
        forwards.snapshot.rows.first { $0.id == forwards.selection }
    }
}

@MainActor struct ForwardActions {
    let store: ForwardsStore
    let window: WindowState
    let status: PickStatus
    let confirmer: any Confirmer
    let pasteboard: any RokanKit.Pasteboard
    let opener: any URLOpener
    var listing: ForwardListing = .page

    static func enabled(_ action: ForwardAction, _ id: String, in store: ForwardsStore, listing: ForwardListing) -> Bool {
        store.forwards.actionEnabled(list: listing, id: id, action: action)
    }

    func enabled(_ action: ForwardAction, _ id: String) -> Bool {
        Self.enabled(action, id, in: store, listing: listing)
    }

    @discardableResult func perform(
        _ action: ForwardAction, _ id: String, decided: @escaping @MainActor (Bool) -> Void = { _ in }
    ) -> Bool {
        guard enabled(action, id) else { return false }
        let (store, listing) = (store, listing)
        switch action {
        case .start, .stop:
            store.switchForward(id, on: action == .start) {
                if action == .start {
                    let pick = status.start()
                    status.finish(pick, error: await store.startListed(id, listing: listing).message)
                } else if Self.enabled(action, id, in: store, listing: listing) {
                    await store.stop(id)
                }
            }
        case .edit: store.beginEdit(id, origin: .page)
        case .routeTest: window.route = .forward(id: id)
        case .copyAddress: return copy(id, store.address(id))
        case .openInBrowser: open(id)
        case .delete: delete(id, decided: decided)
        }
        return true
    }

    @discardableResult func copy(_ id: String, _ text: String) -> Bool {
        guard enabled(.copyAddress, id), !text.isEmpty else { return false }
        pasteboard.copy(text)
        return true
    }

    private func open(_ id: String) {
        let pick = status.start()
        let opened = store.url(id).flatMap { URL(string: $0) }.map { opener.open($0) } ?? false
        status.finish(pick, error: opened ? nil : L("ui-forward-open-failed"))
    }

    private func delete(_ id: String, decided: @escaping @MainActor (Bool) -> Void) {
        guard let row = store.rows(listing).first(where: { $0.id == id }) else { return }
        let confirmation = Confirmation(
            title: L("ui-forward-delete-confirm"), message: row.title, action: L("ui-delete"),
            cancel: L("ui-cancel"), identifier: "forward-delete"
        )
        Task { [store, status, confirmer, listing] in
            let proceeds = await confirmer.confirm(confirmation) && Self.enabled(.delete, id, in: store, listing: listing)
            decided(proceeds)
            guard proceeds else { return }
            let pick = status.start()
            status.finish(pick, error: await store.delete(id).message)
        }
    }
}

public struct ForwardsPage: View {
    @Environment(ForwardsStore.self) private var forwards
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @Environment(\.pasteboard) private var pasteboard
    @Environment(\.urlOpener) private var opener
    @State private var width: CGFloat = 0
    @State private var toolbarWidth: CGFloat = 0

    public init() {}

    public var body: some View {
        let theme = settings.theme
        let model = ForwardsPageModel(forwards: forwards, window: window, confirmer: confirmer)
        let actions = ForwardActions(
            store: forwards, window: window, status: window.forwardsStatus, confirmer: confirmer,
            pasteboard: pasteboard, opener: opener
        )
        let record = ColumnRecord(table: "forwards", defs: forwards.snapshot.columns, settings: settings, status: window.forwardsStatus)
        let columns = record.columns()
        let scale = CGFloat(theme.metrics.scale)
        let retained = Set(TableLayout.shown(columns, available: 0, scale: scale))
        let need = max(columns.filter { retained.contains($0.id) }.reduce(0) { $0 + $1.points(scale) }, toolbarWidth)
        VStack(alignment: .leading, spacing: 0) {
            ForwardsToolbar(model: model) { toolbarWidth = $0 }
            .frame(minWidth: 0, maxWidth: .infinity)
            Group {
                switch model.content {
                case .loading:
                    Color.clear
                case .table:
                    ForwardTable(
                        store: forwards, record: record, columns: columns, theme: theme, width: width, settings: settings,
                        window: window, actions: actions
                    )
                    .choosesColumns { ColumnChooser(identifier: "forwards-columns-panel", record: record, close: $0) }
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                case .empty:
                    emptyState(model)
                case .noMatch:
                    NoMatches(title: L("ui-forwards-no-match"), page: "forwards", clear: model.clearFilter)
                }
            }
            if let error = model.error {
                ErrorText(text: error)
                    .lineLimit(1)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
                    .accessibilityIdentifier("forwards-error")
            }
            ForwardKinds().frame(minWidth: 0, maxWidth: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .onChange(of: need, initial: true) { window.centerMin["forwards"] = need }
        .task { await forwards.reload() }
    }

    private func emptyState(_ model: ForwardsPageModel) -> some View {
        let theme = settings.theme
        return VStack(spacing: theme.spacing(3)) {
            Text(L("ui-forwards-empty"))
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textTertiary))
            ForwardsToolbar.newButton(model, identifier: "forwards-empty-new")
        }
        .padding(theme.spacing(2))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("forwards-empty")
    }
}

struct ForwardKinds: View {
    private struct Kind {
        let title: String
        let flag: String
        let about: String
        let from: (String, String)
        let to: (String, String)
    }

    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        let (local, remote) = (L("ui-forward-node-local"), L("ui-forward-node-remote"))
        let kinds = [
            Kind(
                title: L("ui-forward-kind-local"), flag: "-L", about: ForwardKindView.local.about, from: (local, "127.0.0.1:8080"),
                to: (remote, "127.0.0.1:8080")
            ),
            Kind(
                title: L("ui-forward-kind-remote"), flag: "-R", about: ForwardKindView.remote.about, from: (remote, "0.0.0.0:9000"),
                to: (local, "127.0.0.1:3000")
            ),
            Kind(
                title: L("ui-forward-kind-dynamic"), flag: "-D", about: ForwardKindView.dynamic.about, from: (local, "127.0.0.1:1080"),
                to: (remote, L("ui-forward-node-exit"))
            ),
        ]
        let hairline = CGFloat(theme.metrics.separator) / displayScale
        DetailGroup(title: L("ui-forward-types")) {
            HStack(alignment: .top, spacing: hairline) {
                ForEach(kinds, id: \.flag) { kind in
                    card(kind).background(theme.color(.background))
                }
            }
            .background(theme.color(.separator))
        }
        .padding(.top, hairline)
        .background(theme.color(.separator))
        .fixedSize(horizontal: false, vertical: true)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("forwards-kinds")
    }

    private func card(_ kind: Kind) -> some View {
        let theme = settings.theme
        let small = Font(theme.font(.small))
        return VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack {
                Text(kind.title).fontWeight(.semibold).foregroundStyle(theme.color(.textEmphasis))
                Text(verbatim: kind.flag).font(.system(size: CGFloat(theme.metrics.caption), design: .monospaced))
                    .foregroundStyle(theme.color(.textTertiary))
            }
            Text(kind.about)
                .foregroundStyle(theme.color(.textSecondary))
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: theme.spacing(1)) {
                node(kind.from)
                VStack(spacing: 0) {
                    Text(verbatim: "SSH").font(small)
                    Image(icon: .arrowRight).glyph(CGFloat(theme.metrics.iconSmall))
                }
                .foregroundStyle(theme.color(.textTertiary))
                .accessibilityHidden(true)
                node(kind.to)
            }
        }
        .font(Font(theme.font(.body)))
        .lineLimit(nil)
        .padding(theme.spacing(2))
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .accessibilityElement(children: .combine)
    }

    private func node(_ node: (String, String)) -> some View {
        let theme = settings.theme
        let box = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return VStack(alignment: .leading, spacing: 0) {
            Text(node.0).fontWeight(.semibold).foregroundStyle(theme.color(.textEmphasis))
            Text(verbatim: node.1)
                .font(.system(size: CGFloat(theme.metrics.caption), design: .monospaced))
                .foregroundStyle(theme.color(.textTertiary))
        }
        .lineLimit(1)
        .minimumScaleFactor(0.8)
        .truncationMode(.middle)
        .padding(.horizontal, theme.spacing(1))
        .padding(.vertical, theme.spacing(1))
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(box.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
    }
}
