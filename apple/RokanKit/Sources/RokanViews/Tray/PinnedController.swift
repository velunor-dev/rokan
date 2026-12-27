// Rust may lock before bridge delivery. Already drawn content lasts until the next refresh.
// The Perf probe observes applied live readings on the main actor and completed image draws on any thread.
// Both rendering and click dispatch read the current Rust lock before disclosing identity.
import AppKit
import Observation
import RokanCore
import RokanKit
import SwiftUI

extension PinsSnapshot {
    func shown(locked: Bool) -> [PinRow] { locked && hideWhenLocked ? [] : rows }
}

@MainActor public struct PinnedActions {
    let raise: (AppPage?) -> Void
    let focus: (String) -> Void
    let connect: (String) -> String
    let showFiles: @MainActor () async -> Void

    public init(
        raise: @escaping (AppPage?) -> Void, focus: @escaping (String) -> Void, connect: @escaping (String) -> String,
        showFiles: @escaping @MainActor () async -> Void
    ) {
        self.raise = raise
        self.focus = focus
        self.connect = connect
        self.showFiles = showFiles
    }
}

@MainActor public final class PinnedController {
    private struct Caption: Equatable {
        let label: String
        let title: String?
        let toolTip: String?
        let length: CGFloat
    }

    private final class Item {
        let connection: String
        let host: any StatusHost
        var rendering: (inputs: PinIcon.Inputs, image: NSImage)?
        var caption: Caption?
        var panelID: String?

        init(connection: String, host: any StatusHost) {
            self.connection = connection
            self.host = host
        }
    }

    private let model: AppModel
    private let stores: Stores
    private let actions: PinnedActions
    private let makeHost: () -> any StatusHost
    private var items: [Item] = []
    public var itemIDs: Set<ObjectIdentifier> { Set(items.map { ObjectIdentifier($0.host) }) }
    public var onReading: ((ObjectIdentifier, HostUsage) -> Void)?
    public var onImageDraw: (@Sendable (ObjectIdentifier) -> Void)?
    public var beforeOpen: (() -> Void)?
    var onOpen: ((String) -> Void)?

    public init(model: AppModel, stores: Stores, actions: PinnedActions, makeHost: @escaping () -> any StatusHost) {
        self.model = model
        self.stores = stores
        self.actions = actions
        self.makeHost = makeHost
        model.onLock { [weak self] in
            self?.dismiss()
            self?.refresh()
        }
        observe()
    }

    public func dismiss() {
        for item in items { item.host.dismiss() }
    }

    private func observe() {
        withObservationTracking {
            _ = model.lock.locked
            refresh()
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
    }

    private func refresh() {
        let snapshot = stores.pins.snapshot
        let locked = model.lockedNow
        let rows = snapshot.shown(locked: locked)
        if rows.map(\.connection) != items.map(\.connection) {
            for item in items { item.host.remove() }
            items = rows.reversed().map { makeItem(connection: $0.connection) }.reversed()
        }
        let icon = PinIcon(alert: model.settings.theme.nsColor(.statusAlert))
        for (index, row) in rows.enumerated() {
            let item = items[index], host = item.host
            let usage = stores.monitor.usage[row.connection]
            let inputs = icon.inputs(state: row.state, usage: usage, style: snapshot.style, metrics: snapshot.metrics, appearance: host.appearance)
            let image: NSImage
            let changed: Bool
            if let cached = item.rendering, cached.inputs == inputs {
                image = cached.image
                changed = false
            } else {
                let id = ObjectIdentifier(host)
                image = icon.render(state: row.state, usage: usage, style: snapshot.style, metrics: snapshot.metrics,
                                    appearance: host.appearance, onDraw: onImageDraw.map { report in { @Sendable in report(id) } })
                item.rendering = (inputs, image)
                changed = true
            }
            let title: String? = if snapshot.showNames && !locked {
                PinIcon.shortName(row.name)
            } else { nil }
            let length: CGFloat = if title != nil { NSStatusItem.variableLength }
                else if snapshot.style == .number { image.size.width + 8 }
                else { NSStatusItem.squareLength }
            let caption = Caption(label: PinIcon.label(row: row, ordinal: index + 1, locked: locked, usage: usage, metrics: snapshot.metrics),
                                  title: title, toolTip: locked ? nil : row.name, length: length)
            if changed || item.caption != caption {
                host.show(image: image, label: caption.label, title: title, toolTip: caption.toolTip, length: length)
                item.caption = caption
            }
            if row.state == .live, let usage, usage.cpu != nil { onReading?(ObjectIdentifier(host), usage) }
        }
    }

    private func makeItem(connection: String) -> Item {
        let item = Item(connection: connection, host: makeHost())
        item.host.clicked = { [weak self, weak item] in
            guard let self, let item else { return }
            if item.host.isPresented && !model.lockedNow { item.host.dismiss(); return }
            open(connection: item.connection)
        }
        item.host.onAppearanceChange = { [weak self, weak item] in
            item?.rendering = nil
            self?.refresh()
        }
        return item
    }

    func open(connection: String) {
        dismiss()
        beforeOpen?()
        if model.lockedNow {
            refresh()
            actions.raise(nil)
            return
        }
        guard let item = items.first(where: { $0.connection == connection }) else { return }
        onOpen?(connection)
        let owner = UUID().uuidString, status = PickStatus(), monitor = stores.pinnedMonitor
        item.panelID = owner
        item.host.onDismiss = { [weak item] in
            monitor.release(owner)
            if item?.panelID == owner { item?.panelID = nil }
        }
        monitor.claim(owner, connection: connection)
        let panel = PinContainer(connection: connection, model: model, stores: stores, status: status) { [weak self, weak item] command in
            guard let self, let item else { return }
            perform(command, item: item, owner: owner, status: status)
        }
        item.host.present(TrayHostingView(panel: panel, model: model))
        if !item.host.isPresented { item.host.onDismiss?() }
    }

    private func ready(_ item: Item, owner: String) -> Bool {
        guard item.panelID == owner else { return false }
        if model.lockedNow {
            item.host.dismiss()
            return false
        }
        return true
    }

    private func perform(_ command: PinCommand, item: Item, owner: String, status: PickStatus) {
        guard ready(item, owner: owner) else { return }
        let connection = item.connection
        switch command {
        case .open:
            item.host.dismiss()
            if !model.lockedNow { actions.raise(nil) }
        case .retry:
            stores.pins.retry(connection)
        case .terminal:
            item.host.dismiss()
            _ = openTerminal(connection)
        case .containers:
            item.host.dismiss()
            guard !model.lockedNow else { return }
            stores.containers.watch(connection, interactive: true)
            actions.raise(.containers)
        case .files:
            Task {
                guard ready(item, owner: owner) else { return }
                item.host.dismiss()
                if openTerminal(connection), !model.lockedNow { await actions.showFiles() }
            }
        case .unpin:
            Task {
                guard ready(item, owner: owner) else { return }
                let pick = status.start()
                let result = await stores.pins.unpin(connection)
                guard ready(item, owner: owner) else { return }
                if let error = result.message { status.finish(pick, error: error) }
                else { item.host.dismiss() }
            }
        }
    }

    private func openTerminal(_ connection: String) -> Bool {
        guard !model.lockedNow else { return false }
        let existing = stores.sessions.snapshot.sessions.first {
            MonitorDisplay.connection(of: $0.target) == connection && $0.status == .connected
        }
        let session: String
        if let existing {
            session = existing.id
            actions.focus(session)
        } else {
            session = actions.connect(connection)
        }
        actions.raise(.terminal)
        return !session.isEmpty
    }
}

private struct PinContainer: View {
    let connection: String
    let model: AppModel
    let stores: Stores
    let status: PickStatus
    let perform: (PinCommand) -> Void

    var body: some View {
        if !model.lockedNow, let row = stores.pins.snapshot.rows.first(where: { $0.connection == connection }) {
            PinPanel(row: row, monitor: stores.pinnedMonitor, error: status.error, perform: perform)
        }
    }
}
