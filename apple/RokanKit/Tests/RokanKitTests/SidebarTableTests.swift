// Offscreen sidebar tests cover interaction, accessibility and incremental row updates.
// Send events directly because the package test process has no application event loop of its own.
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct SidebarTableTests {
    @MainActor private struct Scene: HostedScene {
        let fixture: Fixture
        let stores: Stores
        let hosts: HostsStore
        let recorder: RecordingHosts
        let window: WindowState
        let sidebar: SidebarModel
        let monitor: MonitorRig
        let naming: GroupNaming
        let frame: NSWindow
        let hosting: NSHostingView<AnyView>

        static func make(
            _ scenario: MockScenario = Fixture.showcase, total: UInt32 = Fixture.Showcase.total, page: AppPage = .overview, reduceMotion: Bool = true
        ) async throws -> Scene {
            let (fixture, stores) = try await Fixture.stores(scenario)
            let recorder = RecordingHosts(fixture.app.hosts())
            let hosts = HostsStore(hosts: recorder, sessions: stores.sessions, bridge: fixture.bridge, app: fixture.model)
            try await fixture.waitUntil { hosts.snapshot.total == total && !stores.forwards.snapshot.loading }
            let window = WindowState()
            let sidebar = SidebarModel(
                model: fixture.model, hosts: hosts, sessions: stores.sessions, editor: stores.editor,
                settings: fixture.model.settings, window: window, confirmer: AnsweringConfirmer(true)
            )
            let hosting = NSHostingView(rootView: AnyView(EmptyView()))
            let frame = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 240, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
            frame.isReleasedWhenClosed = false
            frame.contentView = hosting
            let scene = Scene(
                fixture: fixture, stores: stores, hosts: hosts, recorder: recorder, window: window, sidebar: sidebar, monitor: MonitorRig(),
                naming: GroupNaming(), frame: frame, hosting: hosting
            )
            scene.show(page: page, reduceMotion: reduceMotion)
            try await scene.until { !scene.cells.isEmpty }
            return scene
        }

        func show(page: AppPage, reduceMotion: Bool) {
            let table = SidebarTable(
                sidebar: sidebar, forwards: stores.forwards, monitor: monitor.store, naming: naming, page: page,
                theme: fixture.model.settings.theme, reduceMotion: reduceMotion
            )
            hosting.rootView = AnyView(table.dropdownHost().environment(fixture.model.settings).environment(stores.keys))
        }

        var table: SidebarTableView {
            var stack: [NSView] = [hosting]
            while let view = stack.popLast() {
                if let table = view as? SidebarTableView { return table }
                stack += view.subviews
            }
            fatalError("no sidebar table")
        }

        var cells: [SidebarCell] {
            var cells: [(Int, SidebarCell)] = []
            table.enumerateAvailableRowViews { rowView, row in
                if let cell = rowView.view(atColumn: 0) as? SidebarCell, !cell.isHidden { cells.append((row, cell)) }
            }
            return cells.sorted { $0.0 < $1.0 }.map(\.1)
        }

        var identifiers: [String] {
            cells.compactMap { $0.accessibilityIdentifier().isEmpty ? nil : $0.accessibilityIdentifier() }
        }

        func cell(_ identifier: String) -> SidebarCell? {
            cells.first { $0.accessibilityIdentifier() == identifier }
        }

        func checkSelection(_ identifier: String, sliding: Bool = false) throws {
            hosting.layoutSubtreeIfNeeded()
            let selected = try #require(cell(identifier))
            let layer = table.selectionLayer
            #expect(selected.isAccessibilitySelected())
            #expect(selected.layer?.backgroundColor == nil)
            #expect(layer.superlayer === table.layer)
            #expect(!layer.isHidden)
            #expect(layer.frame == table.convert(selected.bounds, from: selected))
            #expect(layer.backgroundColor == fixture.model.settings.theme.nsColor(.selectionNav).cgColor)
            let raised = fixture.model.settings.theme.elevation.raised
            #expect(layer.shadowOpacity == Float(raised.contact.opacity) && layer.shadowOffset.height > 0)
            let edge = try #require(layer.sublayers?.first)
            #expect(edge.frame.minY == 0 && edge.frame.width == layer.bounds.width - 2 * layer.cornerRadius && edge.backgroundColor != nil)
            for key in ["position", "bounds"] {
                #expect((layer.animation(forKey: key) is CASpringAnimation) == sliding)
            }
        }

        func click(_ cell: SidebarCell, x: CGFloat, between: () -> Void = {}) {
            let point = cell.convert(NSPoint(x: x, y: cell.bounds.midY), to: nil)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [], timestamp: 0, windowNumber: frame.windowNumber, context: nil,
                    eventNumber: 0, clickCount: 1, pressure: 1
                )!
                if type == .leftMouseDown {
                    table.mouseDown(with: event)
                    between()
                } else {
                    table.mouseUp(with: event)
                }
            }
        }

        func menu(_ cell: SidebarCell) -> NSMenu? {
            let event = NSEvent.mouseEvent(
                with: .rightMouseDown, location: cell.convert(NSPoint(x: cell.bounds.midX, y: cell.bounds.midY), to: nil), modifierFlags: [],
                timestamp: 0, windowNumber: frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
            )!
            return table.contextItems(for: event)
        }

        func key(_ characters: String, code: UInt16, shift: Bool = false, modifiers: NSEvent.ModifierFlags = []) {
            let event = NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: modifiers.union(shift ? .shift : []), timestamp: 0, windowNumber: frame.windowNumber,
                context: nil,
                characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code
            )!
            FocusVisible.shared.note(event)
            table.keyDown(with: event)
        }

        var rowsAnimate: Bool {
            hosting.layoutSubtreeIfNeeded()
            var keys: [String] = []
            table.enumerateAvailableRowViews { rowView, _ in keys += rowView.layer?.animationKeys() ?? [] }
            return !keys.isEmpty
        }

        func runningForward() async throws -> String {
            let id = Fixture.Showcase.forwards[3]
            try await stores.forwards.start(id).get()
            try await until { stores.forwards.snapshot.runningRows.contains { $0.id == id && $0.state == .running } }
            return id
        }

        func members(_ group: String?) -> [String] {
            fixture.app.hosts().groupHosts(group: group, offset: 0, limit: 200).hosts.map { "sidebar-host-\($0.id)" }
        }

        func close() {
            fixture.close(frame)
        }
    }

    @Test func rowsCarryTheSwiftUIRowsIdentifiersRolesAndActions() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        #expect(!s.table.floatsGroupRows)
        let production = Fixture.Showcase.production
        let ids = s.identifiers
        #expect(Array(ids.prefix(SidebarModel.scopes.count)) == SidebarModel.scopes.map { "sidebar-scope-\($0.name)" })
        #expect(ids.contains("sidebar-group-\(production)"))
        let scope = try #require(s.cell("sidebar-scope-all"))
        #expect(scope.accessibilityRole() == .button)
        #expect(scope.accessibilityLabel() == L("ui-scope-all"))
        #expect(scope.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformPress)))
        #expect(!scope.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformIncrement)))
        let group = try #require(s.cell("sidebar-group-\(production)"))
        #expect(group.accessibilityLabel() == s.hosts.snapshot.groups.first { $0.id == production }?.name)
        #expect(group.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformIncrement)))
        #expect(group.accessibilityPerformIncrement())
        #expect(s.window.expandedGroups.contains(production))
        #expect(group.accessibilityPerformDecrement())
        #expect(!s.window.expandedGroups.contains(production))
        let titles = s.cells.compactMap { $0 as? TitleCell }.flatMap { $0.accessibilityChildren() as? [NSAccessibilityElement] ?? [] }
        #expect(titles.contains { $0.accessibilityRole()?.rawValue == "AXHeading" && $0.accessibilityLabel() == L("ui-sidebar-groups") })
        #expect(titles.contains { $0.accessibilityRole() == .button && $0.accessibilityIdentifier() == "sidebar-group-new" })
    }

    @Test(arguments: [false, true])
    func scopeSelectionFollowsKeyboardAndScroll(reduced: Bool) async throws {
        let s = try await Scene.make(reduceMotion: reduced)
        defer { s.close() }
        let table = s.table
        s.frame.setContentSize(NSSize(width: table.bounds.width, height: table.rect(ofRow: SidebarModel.scopes.count).maxY))
        try s.checkSelection("sidebar-scope-all")
        let fade = try #require(table.enclosingScrollView?.subviews.compactMap { $0 as? EdgeFade }.first)
        #expect(!fade.top && fade.bottom)
        #expect(s.frame.makeFirstResponder(table))
        #expect(!fade.top && !fade.bottom)
        table.coordinator?.enter(forward: true)
        let moves: [(Int, UInt16, String)] = [
            (NSDownArrowFunctionKey, 125, "favorites"),
            (NSDownArrowFunctionKey, 125, "recent"),
            (NSUpArrowFunctionKey, 126, "favorites"),
        ]
        table.layer?.speed = 0 // Other tests can hold the main thread until the slide is over.
        for (key, code, name) in moves {
            s.key(String(UnicodeScalar(key)!), code: code)
            let id = "sidebar-scope-\(name)"
            try await s.until { s.cell(id)?.isAccessibilitySelected() == true }
            try s.checkSelection(id, sliding: !reduced)
        }
        table.layer?.speed = 1
        table.scrollRowToVisible(table.numberOfRows - 1)
        try await s.until { !table.visibleRect.intersects(table.rect(ofRow: 1)) }
        #expect(table.selectionLayer.animationKeys() == nil)
        #expect(table.selectionLayer.frame == table.rect(ofRow: 1))
        table.scrollRowToVisible(0)
        try await s.until { s.cell("sidebar-scope-favorites") != nil }
        try s.checkSelection("sidebar-scope-favorites")
    }

    @Test func selectionTracksRowsInsertedAndRemovedAboveIt() async throws {
        let s = try await Scene.make(reduceMotion: false)
        defer { s.close() }
        let id = "sidebar-group-\(Fixture.Showcase.staging)"
        s.hosts.setScope(.group(id: Fixture.Showcase.staging))
        try await s.until { s.cell(id)?.isAccessibilitySelected() == true }
        try s.checkSelection(id)
        let before = s.table.selectionLayer.frame
        s.window.expandedGroups.insert(Fixture.Showcase.production)
        try await s.until { s.cell("sidebar-group-\(Fixture.Showcase.databases)") != nil }
        try s.checkSelection(id)
        #expect(s.table.selectionLayer.frame.minY > before.minY)
        s.window.expandedGroups.remove(Fixture.Showcase.production)
        try await s.until { s.cell("sidebar-group-\(Fixture.Showcase.databases)") == nil }
        try s.checkSelection(id)
        #expect(s.table.selectionLayer.frame == before)
    }

    @Test func aGroupExpandsAndCollapsesInPlace() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (production, databases) = (Fixture.Showcase.production, Fixture.Showcase.databases)
        let before = s.identifiers
        s.window.expandedGroups.insert(production)
        let direct = s.members(production)
        try await s.until { s.identifiers.contains(direct[0]) }
        let ids = s.identifiers
        let at = try #require(ids.firstIndex(of: "sidebar-group-\(production)"))
        #expect(ids[at + 1] == "sidebar-group-\(databases)")
        #expect(Array(ids[(at + 2)...].prefix(direct.count)) == direct)
        let host = try #require(s.cell(direct[0]))
        let menu = try #require(s.menu(host))
        #expect(menu.items.contains { $0.identifier?.rawValue == "host-action-edit" })
        #expect(menu.items.first { $0.identifier?.rawValue == "host-action-move" }?.submenu != nil)
        #expect(host.accessibilityRole() == .button)
        #expect(!host.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformIncrement)))
        s.window.expandedGroups.remove(production)
        try await s.until { s.identifiers == before }
    }

    private func pointsDown(_ chevron: CALayer) -> Bool? {
        guard let contents = chevron.contents else { return nil }
        let image = contents as! CGImage
        let (width, height) = (image.width, image.height)
        var pixels = [UInt8](repeating: 0, count: width * height * 4)
        pixels.withUnsafeMutableBytes { bytes in
            let context = CGContext(
                data: bytes.baseAddress, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4,
                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            )
            context?.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        let ink = (0..<width * height).filter { pixels[$0 * 4 + 3] > 0 }
        let (xs, ys) = (ink.map { $0 % width }, ink.map { $0 / width })
        return xs.max()! - xs.min()! > ys.max()! - ys.min()!
    }

    @Test func withReduceMotionAToggleChangesTheRowsAndTheChevronAtOnce() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let group = try #require(s.cell("sidebar-group-\(production)") as? ItemCell)
        let rows = s.table.numberOfRows
        s.window.expandedGroups.insert(production)
        #expect(s.table.numberOfRows > rows)
        #expect(pointsDown(group.chevron) == true)
        #expect(group.chevron.animationKeys() == nil)
        #expect(!s.rowsAnimate)
    }

    @Test func refreshingGroupMembersDoesNotAnimateRows() async throws {
        let s = try await Scene.make(reduceMotion: false)
        defer { s.close() }
        let group = Fixture.Showcase.production
        let member = try #require(s.members(group).first)
        s.hosts.setQuery("no host is named this")
        try await s.until { s.hosts.groupHost(group, at: 0) == nil }
        s.window.expandedGroups.insert(group)
        s.commitFrame()
        try await s.until { !s.rowsAnimate && s.cells.allSatisfy { $0.layer?.animation(forKey: "expand") == nil } }
        for query in ["", "no host is named this"] {
            s.hosts.setQuery(query)
            try await s.until { (s.cell(member) != nil) == query.isEmpty }
            #expect(!s.rowsAnimate)
            #expect(s.cells.allSatisfy { $0.layer?.animation(forKey: "expand") == nil })
        }
    }

    @Test(arguments: [UInt32(50), 51])
    func groupHeightStopsAnimatingAboveFiftyRows(count: UInt32) async throws {
        let s = try await Scene.make(.populated(connections: count, groups: 1), total: count, reduceMotion: false)
        defer { s.close() }
        let group = try #require(s.hosts.snapshot.groups.first)
        let first = try #require(s.members(group.id).first)
        s.window.expandedGroups.insert(group.id)
        #expect(s.rowsAnimate == (count <= 50))
        let cell = try #require(s.cell(first))
        let entrance = try #require(cell.layer?.animation(forKey: "expand") as? CAAnimationGroup)
        let keys = try #require(entrance.animations?.compactMap { ($0 as? CABasicAnimation)?.keyPath })
        #expect(keys == (count <= 50 ? ["opacity", "transform.translation.y"] : ["opacity"]))
        s.window.expandedGroups.remove(group.id)
        #expect(s.rowsAnimate == (count <= 50))
    }

    @Test func aToggleSlidesTheRowsAndTurnsTheChevronAndASecondToggleMidwayEndsRight() async throws {
        let s = try await Scene.make(reduceMotion: false)
        defer { s.close() }
        let production = Fixture.Showcase.production
        let before = s.identifiers
        let group = try #require(s.cell("sidebar-group-\(production)") as? ItemCell)
        let rows = s.table.numberOfRows
        s.window.expandedGroups.insert(production)
        #expect(s.table.numberOfRows > rows)
        #expect(pointsDown(group.chevron) == true)
        #expect(group.chevron.animation(forKey: "turn") != nil)
        #expect(s.rowsAnimate)
        s.window.expandedGroups.remove(production)
        #expect(s.table.numberOfRows == rows)
        #expect(pointsDown(group.chevron) == false)
        #expect(group.chevron.animation(forKey: "turn") != nil)
        s.commitFrame()
        try await s.until { s.identifiers == before && group.chevron.animationKeys() == nil }
        s.window.expandedGroups.insert(production)
        let direct = s.members(production)
        s.commitFrame()
        try await s.until { s.identifiers.contains(direct[0]) && group.chevron.animationKeys() == nil }
        #expect(s.identifiers.filter { direct.contains($0) } == direct)
        #expect(Set(s.identifiers).count == s.identifiers.count)
        #expect(pointsDown(group.chevron) == true)
    }

    @Test func aClickOnTheChevronTogglesAGroupAndOnTheRowSelectsIt() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let theme = s.fixture.model.settings.theme
        let group = try #require(s.cell("sidebar-group-\(production)"))
        s.click(group, x: theme.spacing(3) / 2)
        #expect(s.window.expandedGroups.contains(production))
        #expect(s.hosts.snapshot.scope != .group(id: production))
        let row = try #require(s.cell("sidebar-group-\(production)"))
        s.click(row, x: row.bounds.midX)
        #expect(s.hosts.snapshot.scope == .group(id: production))
        #expect(s.window.expandedGroups.contains(production))
        try await s.until { s.cell("sidebar-group-\(production)")?.isAccessibilitySelected() == true }
        let scope = try #require(s.cell("sidebar-scope-favorites"))
        s.click(scope, x: scope.bounds.midX)
        #expect(s.hosts.snapshot.scope == .favorites)
    }

    @Test func sessionMenuTargetsTheClickedSession() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await s.until { !s.sidebar.sessionList.isEmpty }
        let session = try #require(s.sidebar.sessionList.first)
        let id = SidebarModel.identifier(session: session)
        try await s.until { s.cell(id) != nil }
        let menu = try #require(s.cell(id).flatMap { s.menu($0) })
        let entries = MenuEntry.entries(menu)
        #expect(entries.map(\.identifier) == ["session-action-switch", "session-action-close"])
        #expect(entries.last?.shortcut == nil)
        s.window.maximized.insert("terminal")
        entries.first?.action()
        #expect(!s.window.maximized.contains("terminal"))
        #expect(s.fixture.model.page == .terminal)
        #expect(s.stores.sessions.focusedSession?.id == session.id)
        entries.last?.action()
        try await s.until { !s.sidebar.sessionList.contains { $0.id == session.id } }
    }

    @Test func aRightClickOnAGroupOffersRenameAndDelete() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let scope = try #require(s.cell("sidebar-scope-all"))
        #expect(s.menu(scope) == nil)
        let group = try #require(s.cell("sidebar-group-\(production)"))
        let menu = try #require(s.menu(group))
        #expect(menu.items.map(\.title) == [L("ui-group-rename"), L("ui-group-delete")])
        #expect(menu.items.map { $0.identifier?.rawValue } == ["sidebar-group-rename", "sidebar-group-delete"])
        menu.performActionForItem(at: 0)
        let name = s.hosts.snapshot.groups.first { $0.id == production }?.name
        var field: NSTextField? {
            var stack: [NSView] = [s.hosting]
            while let view = stack.popLast() {
                if let field = view as? NSTextField, field.accessibilityIdentifier() == "sidebar-group-name" { return field }
                stack += view.subviews
            }
            return nil
        }
        try await s.until { field?.stringValue == name }
        #expect(!s.identifiers.contains("sidebar-group-\(production)"))
    }

    @Test func tabWalksTheFocusStopsAndAFocusedGroupTakesTheTreeKeys() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let table = s.table
        let coordinator = try #require(table.coordinator)
        #expect(s.frame.makeFirstResponder(table))
        coordinator.enter(forward: true)
        #expect(coordinator.focus == .init(key: .scope(0), part: .main))
        s.key("\t", code: 48)
        #expect(coordinator.focus == .init(key: .scope(1), part: .main))
        s.key("\u{19}", code: 48, shift: true)
        #expect(coordinator.focus == .init(key: .scope(0), part: .main))
        s.key("\t", code: 48)
        s.key(" ", code: 49)
        #expect(s.hosts.snapshot.scope == .favorites)
        for _ in 0..<20 where coordinator.focus?.key != .group(production) { s.key("\t", code: 48) }
        #expect(coordinator.focus?.key == .group(production))
        #expect(coordinator.focusRect != nil)
        s.key(String(UnicodeScalar(NSRightArrowFunctionKey)!), code: 124)
        #expect(s.window.expandedGroups.contains(production))
        s.key(String(UnicodeScalar(NSLeftArrowFunctionKey)!), code: 123)
        #expect(!s.window.expandedGroups.contains(production))
        s.key("\r", code: 36)
        #expect(s.hosts.snapshot.scope == .group(id: production))
        let staging = try #require(s.cell("sidebar-group-\(Fixture.Showcase.staging)"))
        s.click(staging, x: staging.bounds.midX)
        #expect(coordinator.focus?.key == .group(Fixture.Showcase.staging), "the keys act on the row that was clicked last")
        for _ in 0..<coordinator.stops.count where coordinator.focus != nil { s.key("\t", code: 48) }
        #expect(coordinator.focus == nil)
        #expect(coordinator.focusRect == nil)
    }

    @Test func aClickActsOnlyWhenItGoesUpOnTheItemItWentDownOn() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let (production, databases, staging) = (Fixture.Showcase.production, Fixture.Showcase.databases, Fixture.Showcase.staging)
        let row = try #require(s.cell("sidebar-group-\(staging)"))
        s.click(row, x: row.bounds.midX) { s.window.expandedGroups.insert(production) }
        #expect(s.cell("sidebar-group-\(databases)") != nil)
        #expect(s.hosts.snapshot.scope != .group(id: databases))
        #expect(s.hosts.snapshot.scope != .group(id: staging))
    }

    @Test func focusOnAHostFollowsTheHostAcrossADataChangeAndFallsBackToItsGroup() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let coordinator = try #require(s.table.coordinator)
        s.window.expandedGroups.insert(production)
        let members = s.fixture.app.hosts().groupHosts(group: production, offset: 0, limit: 200).hosts
        try #require(members.count > 1)
        let target = members[1]
        #expect(s.frame.makeFirstResponder(s.table))
        for _ in 0..<40 where coordinator.focus?.host != target.id { s.key("\t", code: 48) }
        #expect(coordinator.focus == .init(key: .hosts(production), offset: 1, part: .main, host: target.id))
        s.hosts.setQuery(target.name)
        try await s.until { coordinator.focus?.offset != 1 || s.hosts.groupHost(production, at: 1)?.id == target.id }
        let focus = try #require(coordinator.focus)
        #expect(focus.host == target.id)
        #expect(s.hosts.groupHost(production, at: focus.offset)?.id == target.id)
        s.hosts.setQuery("no host is named this")
        try await s.until { coordinator.focus?.key != .hosts(production) }
        #expect(coordinator.focus == .init(key: .group(production), part: .main))
    }

    @Test func spaceOnAFocusedHostScrolledAwayStillOpensIt() async throws {
        let s = try await Scene.make(.populated(connections: 5000, groups: 1), total: 5000)
        defer { s.close() }
        let group = try #require(s.hosts.snapshot.groups.first)
        let coordinator = try #require(s.table.coordinator)
        s.window.expandedGroups.insert(group.id)
        #expect(s.frame.makeFirstResponder(s.table))
        for _ in 0..<40 where coordinator.focus?.key != .hosts(group.id) { s.key("\t", code: 48) }
        let focus = try #require(coordinator.focus)
        let row = try #require(coordinator.row(focus))
        let last = try #require(coordinator.row(.init(key: .hosts(group.id), offset: 4999, part: .main)))
        s.table.scrollRowToVisible(last)
        try await s.until { !s.table.rows(in: s.table.visibleRect).contains(row) }
        s.key(" ", code: 49)
        try await s.until { s.fixture.model.page == .terminal || s.window.sheet == .editor }
    }

    @Test func voiceOverFollowsTheFocusedStop() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let coordinator = try #require(s.table.coordinator)
        #expect(s.frame.makeFirstResponder(s.table))
        coordinator.enter(forward: true)
        s.key("\t", code: 48)
        #expect(s.table.accessibilityFocusedUIElement as? NSView === s.cell("sidebar-scope-favorites"))
        for _ in 0..<20 where coordinator.focus?.part != .add { s.key("\t", code: 48) }
        let add = try #require(s.table.accessibilityFocusedUIElement as? NSAccessibilityElement)
        #expect(add.accessibilityIdentifier() == "sidebar-group-new")
        #expect(add.accessibilityRole() == .button)
    }

    @Test func aGroupsMenuOpensFromTheKeyboardAndVoiceOverAndAModifiedReturnIsNotReturn() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        let coordinator = try #require(s.table.coordinator)
        let group = try #require(s.cell("sidebar-group-\(production)"))
        #expect(group.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformShowMenu)))
        let scope = try #require(s.cell("sidebar-scope-all"))
        #expect(!scope.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformShowMenu)))
        #expect(s.frame.makeFirstResponder(s.table))
        for _ in 0..<20 where coordinator.focus?.key != .group(production) { s.key("\t", code: 48) }
        let focus = try #require(coordinator.focus)
        let row = try #require(coordinator.row(focus))
        let anchor = s.table.selectionAnchorRect
        #expect(anchor == s.table.rect(ofRow: row))
        let event = NSEvent.mouseEvent(
            with: .rightMouseDown, location: s.table.convert(NSPoint(x: anchor.midX, y: anchor.midY), to: nil), modifierFlags: [], timestamp: 0,
            windowNumber: s.frame.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1
        )!
        #expect(s.table.contextItems(for: event)?.items.map(\.title) == [L("ui-group-rename"), L("ui-group-delete")])
        s.key("\r", code: 36, modifiers: .control)
        #expect(s.hosts.snapshot.scope != .group(id: production))
        s.key("\r", code: 36)
        #expect(s.hosts.snapshot.scope == .group(id: production))
    }

    @Test func aTerminalHeadingIsAHeadingWhoseChevronTurnsAndShowsOnHover() async throws {
        let s = try await Scene.make(page: .terminal, reduceMotion: false)
        defer { s.close() }
        let production = Fixture.Showcase.production
        let heading = try #require(s.cell("sidebar-heading-\(production)") as? HeadingCell)
        #expect(heading.accessibilityRole()?.rawValue == "AXHeading")
        #expect(heading.isAccessibilitySelectorAllowed(#selector(NSView.accessibilityPerformDecrement)))
        #expect(heading.chevron.isHidden)
        heading.hover(.main, animated: false)
        #expect(!heading.chevron.isHidden)
        #expect(pointsDown(heading.chevron) == true)
        s.window.collapsedGroups.insert(production)
        #expect(heading.chevron.animation(forKey: "turn") != nil)
        #expect(pointsDown(heading.chevron) == false)
        heading.hover(nil, animated: false)
        #expect(heading.chevron.isHidden)
    }

    @Test func everyShownCellIsVisible() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        var all: [NSView] {
            var views: [NSView] = []
            s.table.enumerateAvailableRowViews { rowView, _ in if let view = rowView.view(atColumn: 0) as? NSView { views.append(view) } }
            return views
        }
        all.forEach { $0.isHidden = true }
        s.table.coordinator?.sync()
        #expect(all.allSatisfy { !$0.isHidden })
    }

    @Test func eachRenameFocusesTheNameField() async throws {
        let s = try await Scene.make()
        defer { s.close() }
        let production = Fixture.Showcase.production
        var field: NSTextField? {
            var stack: [NSView] = [s.hosting]
            while let view = stack.popLast() {
                if let field = view as? NSTextField, field.accessibilityIdentifier() == "sidebar-group-name" { return field }
                stack += view.subviews
            }
            return nil
        }
        let focused = { (s.frame.firstResponder as? NSTextView)?.delegate === field }
        for _ in 0..<2 {
            let group = try #require(s.cell("sidebar-group-\(production)"))
            try #require(s.menu(group)).performActionForItem(at: 0)
            try await s.until { field != nil && focused() }
            #expect(s.frame.makeFirstResponder(s.table))
            s.naming.cancel()
            try await s.until { s.cell("sidebar-group-\(production)") != nil }
        }
    }

    @Test func spinnerStepOnlyInvalidatesDrawing() async throws {
        let fixture = try await Fixture.make(.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let cell = ItemCell(frame: CGRect(x: 0, y: 0, width: 140, height: 30))
        let window = NSWindow(contentRect: cell.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        defer { window.close() }
        window.contentView = cell
        var row = ItemCell.Content(title: "Session", identifier: "session", leading: .symbol(.terminalWindow))
        cell.show(row, theme: theme)
        cell.layoutSubtreeIfNeeded()
        #expect(!cell.needsLayout)
        cell.needsDisplay = false
        row.step += 1
        cell.show(row, theme: theme)
        #expect(cell.needsDisplay)
        #expect(!cell.needsLayout)
        row.title += " changed"
        cell.show(row, theme: theme)
        #expect(cell.needsLayout)
    }

    @Test(arguments: [false, true]) func keyboardMenuDeletesTheFilteredOutForward(fail: Bool) async throws {
        let s = try await Scene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let store = s.stores.forwards
        let id = try await s.runningForward()
        store.setFilter(ForwardFilter(query: "", scope: .failed, kind: nil, connection: nil))
        #expect(!store.snapshot.rows.contains { $0.id == id })
        let previous = Set(store.snapshot.allRows.map(\.id))
        let owner = try #require(s.table.coordinator)
        let stop = SidebarTable.Stop(key: .forward(id), part: .main)
        try await s.until { owner.stops.contains(stop) }
        #expect(s.frame.makeFirstResponder(s.table))
        for _ in owner.stops where owner.focus != stop { s.key("\t", code: 48) }
        #expect(owner.focus == stop)
        #expect(owner.focusRect?.isEmpty == false)
        if fail {
            s.fixture.app.mockFailNext(call: MockCall.deleteForward)
            s.key("\u{f70d}", code: 109, shift: true, modifiers: .function)
        } else {
            s.key("\u{f735}", code: 110)
        }
        try await s.until { AX.find("forward-action-delete", in: s.frame) != nil }
        AX.press(try #require(AX.find("forward-action-delete", in: s.frame)))
        if fail {
            try await s.until { s.window.sidebarStatus.error?.isEmpty == false }
        } else {
            try await s.until { !store.snapshot.allRows.contains { $0.id == id } }
        }
        #expect(!store.snapshot.runningRows.contains { $0.id == id })
        #expect(s.window.forwardsStatus.error == nil)
        #expect(Set(store.snapshot.allRows.map(\.id)) == (fail ? previous : previous.subtracting([id])))
    }

    @Test func aForwardsSpinnerTurnsUntilReduceMotion() async throws {
        let s = try await Scene.make(reduceMotion: false)
        defer { s.close() }
        let id = try await s.runningForward()
        #expect(s.fixture.app.mockForwardStep(forward: id, step: .lost))
        var cell: ForwardCell? { s.cell("sidebar-forward-\(id)") as? ForwardCell }
        try await s.until { cell?.content?.dot == .spinner }
        let menu = try #require(cell.flatMap { s.menu($0) })
        #expect(menu.items.compactMap { ($0.representedObject as? ForwardActions.MenuPick)?.action } == s.stores.forwards.menu(id).map(\.action))
        let first = try #require(cell?.content?.step)
        try await s.until { cell?.content?.step != first }
        s.show(page: .overview, reduceMotion: true)
        try await s.until { s.table.coordinator?.spinning == false && cell?.content?.step == 0 }
    }

    @Test func aLargeGroupFetchesOnlyTheBlocksOnScreen() async throws {
        let s = try await Scene.make(.populated(connections: 5000, groups: 1), total: 5000)
        defer { s.close() }
        let group = try #require(s.hosts.snapshot.groups.first)
        let rows = s.table.numberOfRows
        s.window.expandedGroups.insert(group.id)
        #expect(s.table.numberOfRows == rows + 5000)
        try await s.until { s.identifiers.contains { $0.hasPrefix("sidebar-host-") } }
        #expect(s.recorder.groupPages.allSatisfy { $0 == [0, 200] })
        let last = try #require(s.table.coordinator?.row(.init(key: .hosts(group.id), offset: 4999, part: .main)))
        s.table.scrollRowToVisible(last)
        try await s.until { s.recorder.groupPages.count == 2 }
        #expect(s.recorder.groupPages.last == [4800, 200])
    }

    @Test func aHostsSampleReconfiguresOnlyItsRow() async throws {
        let s = try await Scene.make(page: .terminal)
        defer { s.close() }
        let hosts = s.cells.compactMap { $0 as? ItemCell }.filter { $0.accessibilityIdentifier().hasPrefix("sidebar-host-") }
        try #require(hosts.count > 2)
        let target = String(hosts[1].accessibilityIdentifier().dropFirst("sidebar-host-".count))
        try await Task.sleep(for: .milliseconds(50))
        let before = hosts.map(\.content)
        var sample = usage(target)
        sample.sidebarText = "CPU 42%"
        s.monitor.stub.script { [sample] in $0.state.hosts = [sample] }
        s.monitor.notify()
        try await s.until { hosts[1].content?.usage?.text == "CPU 42%" }
        #expect(hosts.enumerated().filter { $0.offset != 1 }.allSatisfy { $0.element.content == before[$0.offset] })
    }
}
