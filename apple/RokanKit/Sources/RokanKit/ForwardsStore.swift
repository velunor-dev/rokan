// ForwardActions and the tray recheck their own presentation before running an action.
// Draft updates share the bridge with the table but never invalidate its rows.
// Keep the task independent of the view so every switch returns its token to Rust.
import Observation
import RokanCore

@MainActor @Observable public final class ForwardsStore: SnapshotStore<ForwardsSnapshot>, SnapshotModel {
    public let forwards: any ForwardsProtocol

    public init(forwards: any ForwardsProtocol, bridge: Bridge) {
        self.forwards = forwards
        super.init(bridge, .forwards, read: forwards.state)
        updateSnapshot()
    }

    override func updateSnapshot() {
        let header = forwards.presentation()
        if editing != header.editing { editing = header.editing }
        if snapshot.listVersion != header.listVersion { super.updateSnapshot() }
    }

    public var pendingSwitches: [String: Bool] { snapshot.pendingSwitches }
    public var selection: String? {
        get { snapshot.selection }
        set { select(newValue, in: .page) }
    }
    public var panelSelection: String? { snapshot.panelSelection }
    public private(set) var editing: ForwardEdit?
    public var collapsed: [String?] { snapshot.collapsed }

    public func switchForward(_ id: String, on: Bool, run: @escaping @MainActor () async -> Void) {
        let token = forwards.beginSwitch(id: id, on: on)
        refresh()
        Task {
            await run()
            forwards.finishSwitch(id: id, token: token)
            refresh()
        }
    }

    public func reload() async {
        _ = await attempt { try await forwards.reload() }
    }

    public func setFilter(_ filter: ForwardFilter) {
        forwards.setFilter(filter: filter)
        refresh()
    }

    @discardableResult public func setSort(column: String, ascending: Bool) async -> Result<Void, StoreError> {
        await attempt { try await forwards.setSort(column: column, ascending: ascending) }
    }

    @discardableResult public func start(_ id: String) async -> Result<Void, StoreError> {
        await attempt { try await forwards.start(id: id) }
    }

    public func startListed(_ id: String, listing: ForwardListing) async -> Result<Void, StoreError> {
        await attempt { try await forwards.startListed(list: listing, id: id) }
    }

    public func startAll() async -> Result<Void, StoreError> {
        await attempt { try await forwards.startAll() }
    }

    public func stop(_ id: String) async {
        await forwards.stop(id: id)
        refresh()
    }

    public func stopAll() async {
        await forwards.stopAll()
        refresh()
    }

    @discardableResult public func delete(_ id: String) async -> Result<Void, StoreError> {
        await attempt { try await forwards.delete(id: id) }
    }

    @discardableResult public func setAutoStart(_ id: String, _ on: Bool) async -> Result<Void, StoreError> {
        await attempt { try await forwards.setAutoStart(id: id, on: on) }
    }

    public func rows(_ listing: ForwardListing) -> [ForwardRow] {
        listing == .page ? snapshot.rows : snapshot.allRows
    }

    public func sections(_ listing: ForwardListing) -> [ForwardSection] {
        listing == .page ? snapshot.sections : snapshot.allSections
    }

    public func selected(in listing: ForwardListing) -> String? {
        listing == .page ? selection : panelSelection
    }

    public func select(_ id: String?, in listing: ForwardListing) {
        forwards.select(list: listing, id: id)
        refresh()
    }

    public func rows(for connection: String) -> [ForwardRow] {
        forwards.rowsFor(connection: connection)
    }

    public func menu(_ id: String) -> [ForwardMenuItem] {
        forwards.menu(id: id)
    }

    public func toggle(section group: String?) {
        forwards.toggleSection(group: group)
        refresh()
    }

    public func details(_ id: String) -> ForwardDetails {
        forwards.details(id: id)
    }

    public func address(_ id: String) -> String {
        forwards.address(id: id)
    }

    public func url(_ id: String) -> String? {
        forwards.url(id: id)
    }

    public func preview(_ input: ForwardInput) -> ForwardPreview {
        forwards.preview(input: input)
    }

    public func hostChoices() async -> Result<[HostChoice], StoreError> {
        await attempt { try await forwards.hostChoices() }
    }

    public func reveal(_ id: String) {
        forwards.reveal(id: id)
        refresh()
    }

    public func beginFromContainer(connection: String, name: String, port: RokanCore.Port) {
        forwards.beginFromContainer(connection: connection, name: name, hostIp: port.hostIp, port: port.hostPort)
        refresh()
    }

    public func beginNew(origin: ForwardOrigin, connection: String?) {
        forwards.beginNew(origin: origin, connection: connection)
        refresh()
    }

    public func beginEdit(_ id: String, origin: ForwardOrigin) {
        forwards.beginEdit(id: id, origin: origin)
        refresh()
    }

    public func update(_ input: ForwardInput) {
        forwards.updateEdit(input: input)
        editing = forwards.presentation().editing
    }

    public func cancelEdit() {
        forwards.cancelEdit()
        refresh()
    }

    public func saveEdit(_ edit: ForwardEdit) async -> Result<String, StoreError> {
        await attempt { try await forwards.saveEdit(edit: edit) }
    }
}
