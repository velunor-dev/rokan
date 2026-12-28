// The cards of the Windows hosts over the mock core, and the store of their pictures over a stub. Which hosts have a
// card and what stands in place of a picture is tested in the core.
// The test of long reasons takes the least width of a card, 272 points before scaling, and as many lines as a text may
// have beside a button.
import AppKit
import Carbon.HIToolbox
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct DesktopCardsTests {
    @MainActor struct Scene {
        let s: StoreScene
        let ids: [String]

        static func make(_ scene: MockDesktopScene?, width: CGFloat = 1_000, kind: RokanCore.App.Type = RokanCore.App.self) async throws -> Scene {
            let s = try await StoreScene.make(kind: kind)
            s.frame.setContentSize(NSSize(width: width, height: 900))
            var ids: [String] = []
            if let scene {
                ids = try #require(await s.fixture.app.mockDesktops(scene: scene))
                for id in ids { _ = s.stores.sessions.connect(connection: id) }
            }
            s.fixture.model.page = .overview
            s.window.visible = true
            s.show(OverviewPage())
            if scene != nil {
                try await s.fixture.waitUntil(seconds: 10) { s.stores.hosts.snapshot.desktops >= UInt32(ids.count) && s.element("desktops") != nil }
            }
            return Scene(s: s, ids: ids)
        }

        var hosts: HostsStore { s.stores.hosts }
        var desktops: DesktopsStore { s.fixture.model.desktops }
        func card(_ index: Int) -> NSObject? { s.element("desktop-\(ids[index])") }
    }

    @Test func noCardsWithoutWindowsHosts() async throws {
        let scene = try await Scene.make(nil)
        defer { scene.s.close() }
        try await scene.s.until { scene.s.window.hostTable.table != nil }
        #expect(scene.hosts.snapshot.desktops == 0 && scene.s.element("desktops") == nil)
    }

    @Test(arguments: [(896, 3), (684, 2), (1_392, 5), (300, 1)]) func columnsFollowTheWidth(width: CGFloat, columns: Int) async throws {
        let theme = try await Fixture.make(Fixture.populated).model.settings.theme
        let scale = CGFloat(theme.metrics.scale)
        let grid = DesktopGrid(width: width * scale, count: 7, metrics: true, theme: theme)
        #expect(grid.columns == columns)
        #expect(grid.card.width * CGFloat(columns) + grid.gap * CGFloat(columns - 1) <= width * scale - 2 * grid.margin)
        let plain = DesktopGrid(width: width * scale, count: 7, metrics: false, theme: theme)
        #expect(grid.card.height - plain.card.height == 32 * scale)
    }

    @Test func theInspectorTakesColumnsNotWidth() async throws {
        let theme = try await Fixture.make(Fixture.populated).model.settings.theme
        let (scale, inspector) = (CGFloat(theme.metrics.scale), CGFloat(theme.metrics.detailWidth))
        for (full, columns) in [(1200, [4, 3]), (900, [3, 2]), (1392, [5, 3]), (720, [2, 1])] {
            let full = CGFloat(full) * scale
            let grids = [full, full - inspector].map { DesktopGrid(width: $0, full: full, count: 7, metrics: true, theme: theme) }
            #expect(grids.map(\.columns) == columns && grids[0].card == grids[1].card, "\(full)")
        }
        #expect(DesktopGrid(width: 200 * scale, full: 1200 * scale, count: 7, metrics: true, theme: theme).card.width <= 200 * scale)
    }

    @Test func theTableKeepsItsShare() async throws {
        let theme = try await Fixture.make(Fixture.populated).model.settings.theme
        let grid = DesktopGrid(width: 900 * CGFloat(theme.metrics.scale), count: 20, metrics: true, theme: theme)
        let room = CGFloat(800)
        #expect(grid.height(room: room, table: 0) == room - grid.heading)
        #expect(grid.height(room: room, table: 100) == room - grid.heading - 100)
        #expect(grid.height(room: room, table: 5_000) == room - grid.heading - room * 0.45)
        #expect(grid.height(room: 50_000, table: 100) == grid.content)
    }

    @Test func eachHostIsShownOnce() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let table = try #require(scene.s.window.hostTable.table)
        try await scene.s.until { table.numberOfRows == Int(scene.hosts.displayCount) }
        #expect(Set(scene.hosts.desktops().map(\.id)) == Set(scene.ids))
        #expect(scene.hosts.shown().allSatisfy { !scene.ids.contains($0) })
        scene.s.window.batch.active = true
        try await scene.s.until { scene.s.element("desktops") == nil && scene.ids.allSatisfy(scene.hosts.shown().contains) }
        scene.s.window.leaveBatch()
        try await scene.s.until { scene.s.element("desktops") != nil && scene.hosts.snapshot.desktops == 3 }
    }

    @Test func cardsAloneHaveNoTable() async throws {
        let scene = try await Scene.make(.only)
        defer { scene.s.close() }
        try await scene.s.until { scene.hosts.snapshot.shown == 0 && scene.s.window.hostTable.table == nil }
        #expect(scene.s.element("desktop-\(scene.ids[0])") != nil)
    }

    @Test func onlyVisibleCardsAreShown() async throws {
        let scene = try await Scene.make(.many)
        defer { scene.s.close() }
        try await scene.s.until { !scene.desktops.cards.isEmpty }
        #expect(scene.desktops.cards.count < 20)
        #expect(scene.desktops.cards[scene.hosts.desktops()[0].id] != nil)
        #expect(scene.desktops.cards[scene.hosts.desktops()[19].id] == nil)
    }

    @Test(arguments: ["collapse", "hide", "leave"]) func hidingDropsThePictures(way: String) async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let host = scene.ids[0]
        try await scene.s.fixture.waitUntil(seconds: 10) { scene.desktops.picture(host) != nil }
        switch way {
        case "collapse": try await scene.s.press("desktops-heading")
        case "hide": scene.s.window.visible = false
        default: scene.s.show(EmptyView())
        }
        try await scene.s.until { scene.desktops.cards.isEmpty && scene.desktops.picture(host) == nil }
    }

    @Test func arrowsMoveInTheGrid() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let ids = scene.hosts.desktops().map(\.id)
        try scene.s.click("desktop-\(ids[0])")
        try await scene.s.until { scene.hosts.selected?.id == ids[0] }
        for (key, code, index) in [(NSRightArrowFunctionKey, kVK_RightArrow, 1), (NSEndFunctionKey, kVK_End, 2),
                                   (NSLeftArrowFunctionKey, kVK_LeftArrow, 1), (NSHomeFunctionKey, kVK_Home, 0)] {
            try scene.s.key(key, code)
            try await scene.s.until { scene.hosts.selected?.id == ids[index] }
        }
        try scene.s.key(NSCarriageReturnCharacter, kVK_Return)
        try await scene.s.until { scene.s.fixture.model.page == .terminal }
    }

    @Test(arguments: [false, true]) func theKeyboardChoosesTheCardItEntersAt(row: Bool) async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let ids = scene.hosts.desktops().map(\.id)
        scene.hosts.selected = row ? scene.hosts.row(at: 0) : nil
        #expect(!ids.contains(scene.hosts.selected?.id ?? ""))
        for _ in 0..<20 where !ids.contains(scene.hosts.selected?.id ?? "") {
            scene.s.frame.selectNextKeyView(nil)
            for _ in 0..<5 { try scene.s.note(NSTabCharacter, kVK_Tab, in: scene.s.frame); scene.s.commitFrame(); try await Task.sleep(for: .milliseconds(10)) }
        }
        #expect(scene.hosts.selected?.id == ids[0])
        try scene.s.key(NSRightArrowFunctionKey, kVK_RightArrow)
        try await scene.s.until { scene.hosts.selected?.id == ids[1] }
    }

    @Test func stepsStayInTheGrid() async throws {
        let theme = try await Fixture.make(Fixture.populated).model.settings.theme
        let grid = DesktopGrid(width: 896 * CGFloat(theme.metrics.scale), count: 7, metrics: true, theme: theme)
        #expect(grid.columns == 3)
        let steps: [(Int, MoveCommandDirection, Int)] = [
            (0, .left, 0), (0, .up, 0), (0, .down, 3), (2, .right, 3), (4, .down, 6), (5, .up, 2), (6, .down, 6), (6, .right, 6),
        ]
        for (from, direction, to) in steps { #expect(grid.step(from: from, direction) == to, "\(from) \(direction)") }
        let pitch = grid.card.height + grid.gap
        #expect(grid.rows(in: CGRect(x: 0, y: 0, width: 10, height: pitch * 1.5)) == 0..<2)
        #expect(grid.rows(in: CGRect(x: 0, y: pitch * 1.5, width: 10, height: pitch)) == 1..<3)
    }

    @Test func oneSelectionAcrossCardsAndTable() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let table = try #require(scene.s.window.hostTable.table)
        let row = try #require((0..<table.numberOfRows).first { if case .host = scene.hosts.item(at: $0) { true } else { false } })
        table.selectRowIndexes([row], byExtendingSelection: false)
        let first = try #require(scene.hosts.selected?.id)
        #expect(!scene.ids.contains(first))
        let card = try #require(scene.hosts.desktops().first)
        scene.s.actions.select(desktop: card)
        #expect(scene.hosts.selected?.id == card.id)
        try await scene.s.until { table.selectedRowIndexes.isEmpty }
        await scene.hosts.reload()
        try await scene.s.until { table.numberOfRows == Int(scene.hosts.displayCount) }
        #expect(scene.hosts.selected?.id == card.id)
        table.selectRowIndexes([row], byExtendingSelection: false)
        #expect(scene.hosts.selected?.id == first)
    }

    @Test func aClickBesideTheCardsChoosesNone() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let rows = try #require(scene.s.window.hostTable.table?.delegate as? HostTable.Coordinator)
        let card = try #require(scene.hosts.desktops().first)
        let place = scene.s.frame.convertFromScreen(AX.frame(try #require(scene.s.element("desktops"))))
        for click in [{ try scene.s.click(at: NSPoint(x: place.minX + 4, y: place.minY + 4)) }, rows.clickedBesideRows] {
            scene.s.actions.select(desktop: card)
            try await scene.s.until { scene.hosts.selected?.id == card.id }
            try click()
            try await scene.s.until { scene.hosts.selected == nil }
        }
    }

    @Test func aDoubleClickOpensTheCardClickedFirst() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let ids = scene.hosts.desktops().map(\.id)
        try scene.s.click("desktop-\(ids[1])")
        #expect(scene.hosts.selected?.id == ids[1], "a click is handled while it is the current event")
        let place = AX.frame(try #require(scene.s.element("desktop-\(ids[0])")))
        let point = scene.s.frame.convertPoint(fromScreen: NSPoint(x: place.midX, y: place.midY))
        let current = try #require(class_getInstanceMethod(NSApplication.self, #selector(getter: NSApplication.currentEvent)))
        let original = method_getImplementation(current)
        defer { method_setImplementation(current, original) }
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            let event = try scene.s.event(type, at: point, clicks: 2)
            let answer: @convention(block) (AnyObject) -> NSEvent? = { _ in event }
            method_setImplementation(current, imp_implementationWithBlock(answer))
            scene.s.frame.sendEvent(event)
        }
        method_setImplementation(current, original)
        try await scene.s.until { scene.s.fixture.model.page == .terminal }
        let sessions = scene.s.stores.sessions.snapshot
        guard case .ssh(let connection, _) = sessions.sessions.first(where: { $0.id == sessions.focused })?.target else {
            Issue.record("no session of a host")
            return
        }
        #expect(connection == ids[1])
    }

    @Test(arguments: ["cards", "batch"]) func theOtherHostsKeepTheSelection(way: String) async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let table = try #require(scene.s.window.hostTable.table)
        let last = table.numberOfRows - 1
        table.selectRowIndexes([last], byExtendingSelection: false)
        let chosen = try #require(scene.hosts.selected?.id)
        for on in [true, false] {
            if way == "batch" { scene.s.window.batch.active = on } else { scene.s.fixture.model.settings.setDesktopCards(!on) }
            try await scene.s.until {
                (scene.hosts.snapshot.desktops == 0) == on && table.numberOfRows == Int(scene.hosts.displayCount)
                    && scene.hosts.shown().firstIndex(of: chosen) != nil && table.selectedRowIndexes.count == 1
            }
            guard case .host(let index) = scene.hosts.item(at: table.selectedRow) else { Issue.record("a heading is selected"); return }
            #expect(scene.hosts.selected?.id == chosen && scene.hosts.row(at: index)?.id == chosen)
        }
    }

    @Test func openingATerminalKeepsAConnectionThatIsBeingMade() async throws {
        let scene = try await Scene.make(nil)
        defer { scene.s.close() }
        let host = try #require(await scene.s.fixture.app.mockDesktops(scene: .mixed)?.first)
        scene.s.fixture.app.mockPromptNext(prompt: .password)
        _ = scene.s.stores.sessions.connect(connection: host)
        let connecting = { if case .connecting = scene.hosts.hosts.row(id: host)?.status { true } else { false } }
        try await scene.s.until { connecting() }
        scene.s.fixture.model.page = .overview
        await scene.s.actions.perform(.openTerminal, rows: [try #require(scene.hosts.hosts.row(id: host))])
        #expect(scene.s.fixture.model.page == .terminal && connecting())
        #expect(scene.s.stores.sessions.snapshot.sessions.count == 1)
    }

    @Test func aSessionThatFailedIsShownInATerminalAndReplacedForFiles() async throws {
        let scene = try await Scene.make(nil)
        defer { scene.s.close() }
        let host = try #require(await scene.s.fixture.app.mockDesktops(scene: .mixed)?.first)
        scene.s.fixture.app.mockFailNext(call: MockCall.openSshTerminal)
        let session = scene.s.stores.sessions.connect(connection: host)
        let status = { scene.hosts.hosts.row(id: host)?.status }
        try await scene.s.until { status() == .failed(session: session) }
        scene.s.fixture.model.page = .overview
        await scene.s.actions.perform(.openTerminal, rows: [try #require(scene.hosts.hosts.row(id: host))])
        #expect(scene.s.fixture.model.page == .terminal && status() == .failed(session: session))
        #expect(scene.s.stores.sessions.snapshot.sessions.map(\.id) == [session])
        scene.s.fixture.model.page = .overview
        await scene.s.actions.perform(.openFiles, rows: [try #require(scene.hosts.hosts.row(id: host))])
        try await scene.s.until { if case .connected = status() { true } else { false } }
        #expect(scene.s.stores.sessions.snapshot.focused != session)
    }

    @Test func connectingFromACardOpensNoTerminal() async throws {
        let scene = try await Scene.make(nil)
        defer { scene.s.close() }
        let host = try #require(await scene.s.fixture.app.mockDesktops(scene: .mixed)?.first)
        let row = { scene.hosts.hosts.row(id: host) }
        try await scene.s.until { scene.desktops.tile(scene.desktops.cards[host], row: row()!)?.action == .connect }
        let before = scene.hosts.snapshot.connected
        scene.s.fixture.app.mockFailNext(call: MockCall.startPin)
        await scene.s.actions.act(.connect, on: try #require(row()), monitor: scene.s.stores.monitor)
        try await scene.s.until { row()?.status == .background(reason: L("pin-failed"), terminal: false) }

        scene.hosts.selected = row()
        scene.s.show(HostInspectorPanel())
        try await scene.s.press("host-detail-retry")
        try await scene.s.until { row()?.status == .connected(sessions: 0) && scene.hosts.snapshot.connected == before + 1 }
        #expect(scene.s.fixture.model.page == .overview && scene.s.stores.sessions.snapshot.sessions.isEmpty)

        try await scene.s.press("host-detail-more")
        try await scene.s.press("host-detail-disconnect")
        try await scene.s.until { row()?.status == .idle && scene.hosts.snapshot.connected == before }
        try await scene.s.press("host-detail-more")
        try await scene.s.until { scene.s.element("host-detail-edit") != nil }
        #expect(scene.s.element("host-detail-disconnect") == nil)
    }

    @Test func aHostKeyInTheBackgroundIsReviewedInATerminal() async throws {
        let scene = try await Scene.make(nil)
        defer { scene.s.close() }
        let host = try #require(await scene.s.fixture.app.mockDesktops(scene: .mixed)?.first)
        let row = { scene.hosts.hosts.row(id: host) }
        #expect(scene.s.fixture.app.mockHostKeyIssue(kind: .mismatch, source: .rokan, session: nil))
        await scene.s.actions.act(.connect, on: try #require(row()), monitor: scene.s.stores.monitor)
        try await scene.s.until { row()?.status == .background(reason: L("pin-key-changed"), terminal: true) }
        await scene.s.actions.connection(try #require(row()))
        #expect(scene.s.fixture.model.page == .terminal && scene.s.stores.sessions.snapshot.sessions.count == 1)
    }

    @Test func installingFromACardChoosesIt() async throws {
        let scene = try await Scene.make(.states)
        defer { scene.s.close() }
        let row = try #require(scene.hosts.desktops().first { $0.name == "pc-no-agent" })
        await scene.s.actions.act(.installAgent, on: row, monitor: scene.s.stores.monitor)
        #expect(scene.hosts.selected?.id == row.id)
    }

    @Test func aChosenHostStaysChosenAsARow() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let card = try #require(scene.hosts.desktops().first)
        scene.s.actions.select(desktop: card)
        scene.s.fixture.model.settings.setDesktopCards(false)
        let table = try #require(scene.s.window.hostTable.table)
        try await scene.s.until { scene.s.element("desktops") == nil && table.selectedRowIndexes.count == 1 }
        #expect(scene.hosts.selected?.id == card.id)
    }

    @Test func everyStateHasItsText() async throws {
        let scene = try await Scene.make(.states)
        defer { scene.s.close() }
        scene.s.frame.setContentSize(NSSize(width: 1_600, height: 2_400))
        let rows = scene.hosts.desktops()
        try await scene.s.fixture.waitUntil(seconds: 10) {
            scene.s.commitFrame()
            return rows.allSatisfy { row in
                guard let card = scene.desktops.cards[row.id] else { return false }
                let tile = scene.desktops.tile(card, row: row)
                return (scene.s.element("desktop-reason-\(row.id)") == nil) == (tile == nil)
                    && (scene.s.element("desktop-action-\(row.id)") == nil) == (tile?.action == nil)
            }
        }
        #expect(rows.count { scene.s.element("desktop-reason-\($0.id)") != nil } >= 10)
    }

    @Test func aCardFollowsTheInstallationOfItsAgent() async throws {
        let scene = try await Scene.make(.states)
        defer { scene.s.close() }
        scene.s.frame.setContentSize(NSSize(width: 1_600, height: 2_400))
        let host = try #require(scene.hosts.desktops().first { $0.name == "pc-no-agent" }?.id)
        func shows(_ part: String, _ text: String) -> Bool {
            scene.s.element("desktop-\(part)-\(host)").map { AX.name($0) + AX.value($0) }?.contains(text) == true
        }
        try await scene.s.fixture.waitUntil(seconds: 10) { scene.s.commitFrame(); return shows("reason", L("desktop-needs-agent")) }
        #expect(scene.s.fixture.app.mockAgent(connection: host, mode: .absentFails) && scene.s.fixture.app.mockHold(call: MockCall.agentInstall))
        try await scene.s.press("desktop-action-\(host)")
        try await scene.s.until { shows("reason", L("monitor-agent-installing")) && scene.s.element("desktop-action-\(host)") == nil }
        #expect(scene.s.fixture.app.mockRelease(call: MockCall.agentInstall))
        try await scene.s.fixture.waitUntil(seconds: 10) { scene.s.commitFrame(); return shows("note", L("win-agent-undone")) }
        #expect(scene.s.element("desktop-action-\(host)") != nil)
    }

    @Test func longReasonsWrapInTheCard() async throws {
        let scene = try await Scene.make(.only, kind: DesktopsApp.self)
        defer { scene.s.close() }
        let theme = scene.s.fixture.model.settings.theme
        let title = "Нет агента Rokan на этом удалённом компьютере", note = "Требуются права администратора. У пользователя alex их нет, подключитесь от имени администратора и повторите попытку"
        (scene.s.fixture.app.desktops() as! WordedDesktops).tile = DesktopTile(icon: .monitor, busy: false, title: title, note: note, failed: false, action: .installAgent, actionLabel: "Установить")
        scene.s.frame.setContentSize(NSSize(width: 3 * 272 * CGFloat(theme.metrics.scale) + 2 * theme.spacing(3), height: 900))
        let id = scene.ids[1]
        try await scene.s.until { scene.s.element("desktop-note-\(id)") != nil }
        let card = AX.frame(try #require(scene.card(1)))
        for (part, role, lines) in [("reason", TextRole.body, 2), ("note", .small, 3)] {
            let frame = AX.frame(try #require(scene.s.element("desktop-\(part)-\(id)")))
            let font = theme.font(role)
            #expect(card.contains(frame) && frame.height + 1 >= CGFloat(lines) * (font.ascender - font.descender), "\(part) \(frame) \(card)")
        }
        #expect(card.contains(AX.frame(try #require(scene.s.element("desktop-action-\(id)")))))
    }

    @Test func theMonitorButtonShowsTheNextOne() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let host = scene.ids[0]
        try await scene.s.until { scene.desktops.cards[host]?.picture?.monitors.count == 2 }
        #expect(scene.s.element("desktop-monitor-\(host)") == nil)
        scene.s.actions.select(desktop: try #require(scene.hosts.desktops().first { $0.id == host }))
        try await scene.s.press("desktop-monitor-\(host)")
        try await scene.s.fixture.waitUntil(seconds: 10) { scene.desktops.cards[host]?.picture?.monitor == 1 }
    }

    @Test func toolsAppearWithTheSelection() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let card = try #require(scene.hosts.desktops().first)
        #expect(scene.s.element("desktop-files-\(card.id)") == nil)
        scene.s.actions.select(desktop: card)
        try await scene.s.press("desktop-files-\(card.id)")
        try await scene.s.until { scene.s.fixture.model.page == .terminal }
    }

    @Test func theMenuOfACardStaysAndGivesTheFocusBack() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let ids = scene.hosts.desktops().map(\.id)
        let more = "desktop-more-\(ids[1])"
        scene.s.actions.select(desktop: scene.hosts.desktops()[0])
        try scene.s.hover("desktop-\(ids[1])")
        try await scene.s.press(more)
        try await scene.s.until { scene.s.menu }
        try scene.s.hover("desktop-\(ids[2])")
        try await Task.sleep(for: .milliseconds(300))
        scene.s.commitFrame()
        #expect(scene.s.menu)
        #expect(scene.s.element(more) != nil)
        try scene.s.key(0x1b, kVK_Escape)
        try await scene.s.until { !scene.s.menu }
        #expect(scene.s.element(more) != nil, "The focus is back on the button")
    }

    @Test func deleteAsksForTheChosenCard() async throws {
        let scene = try await Scene.make(.mixed)
        defer { scene.s.close() }
        let row = scene.hosts.desktops()[1]
        scene.s.confirmer.answer = false
        try scene.s.click("desktop-\(row.id)")
        try await scene.s.until { scene.hosts.selected?.id == row.id }
        try scene.s.key(NSDeleteCharacter, kVK_Delete)
        try await scene.s.until { scene.s.confirmer.asked.count == 1 }
        #expect("\(scene.s.confirmer.asked)".contains(row.name))
    }

    @Test func theColumnSwitchTurnsCardsIntoATableWithColumnsToFit() async throws {
        let scene = try await Scene.make(.only, width: 1_440)
        defer { scene.s.close() }
        let heading = scene.s.frame.convertFromScreen(AX.frame(try #require(scene.s.element("desktops-heading"))))
        try scene.s.rightClick(at: NSPoint(x: heading.midX, y: heading.midY))
        try await scene.s.until { scene.s.element("columns-grouped") != nil }
        try scene.s.key(0x1b, kVK_Escape)
        try await scene.s.until { scene.s.element("columns-grouped") == nil }
        #expect(try #require(scene.s.element("desktops-heading")).perform(#selector(NSView.accessibilityPerformShowMenu)) != nil)
        try await scene.s.until { scene.s.element("columns-grouped") != nil }
        #expect(["columns-fit", "columns-reset", "columns-name", "columns-uptime"].allSatisfy { scene.s.element($0) == nil })
        #expect(["os", "cpu", "memory", "disk", "latency"].allSatisfy { scene.s.element("columns-\($0)") != nil })
        try await scene.s.press("columns-desktops")
        try await scene.s.until {
            scene.s.element("columns-fit") != nil && scene.s.element("desktops") == nil
                && scene.ids.allSatisfy(scene.hosts.shown().contains)
        }
        #expect(!scene.s.fixture.model.settings.desktopCards)
    }
}

@MainActor struct DesktopsStoreTests {
    private final class Stub: DesktopsProtocol, @unchecked Sendable {
        var cards: [DesktopCard] = []
        var hidden: [String] = []

        func hosts() -> [String] { cards.map(\.host) }
        func has(host: String) -> Bool { cards.contains { $0.host == host } }
        func card(host: String) -> DesktopCard? { cards.first { $0.host == host } }
        func settable(host: String) -> Bool { true }
        func show(owner: String, hosts: [String]) {}
        func hide(owner: String) { hidden.append(owner) }
        func snapshot() -> [DesktopCard] { cards }
        func picture(host: String, id: String) -> Data? { Data(id.utf8) }
        func setMonitor(host: String, number: UInt32) {}
        func preview(host: String) async throws -> Bool { true }
        func setPreview(host: String, on: Bool) async throws {}
        func showSettings(owner: String, host: String?) {}
        func settings(host: String) -> DesktopSettings? { nil }
        func allowPreview(host: String, on: Bool) {}
        func allowAi(host: String, on: Bool) {}
        func takeFailure() -> String? { nil }
        func access(host: String) async throws -> DesktopAccess { DesktopAccess(allowed: false, stoppedAt: nil) }
        func setAccess(host: String, on: Bool) async throws {}
        func menu(host: String) -> [[MenuItem]] { [] }
        func tile(card: DesktopCard?, row: HostRow) -> DesktopTile? { nil }

        func shows(_ id: String?) {
            let picture = id.map { DesktopPicture(id: $0, width: 1, height: 1, user: "", monitor: 0, monitors: [], at: 0) }
            cards = [DesktopCard(host: "a", state: .live, picture: picture, stale: false)]
        }
    }

    @MainActor private final class Decoder {
        var asked: [(id: String, side: Int)] = []
        var waiting: [CheckedContinuation<CGImage?, Never>] = []

        func decode(_ data: Data, _ side: Int) async -> CGImage? {
            asked.append((String(decoding: data, as: UTF8.self), side))
            return await withCheckedContinuation { waiting.append($0) }
        }

        func answer(width: Int) {
            waiting.removeFirst().resume(returning: CGContext(
                data: nil, width: width, height: 1, bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpaceCreateDeviceRGB(),
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
            )?.makeImage())
        }
    }

    @Test func aLateDecodeIsDropped() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let (stub, decoder) = (Stub(), Decoder())
        let store = DesktopsStore(stub, bridge: fixture.bridge) { await decoder.decode($0, $1) }
        stub.shows("one")
        store.show(["a"], side: 100, by: "page")
        try await fixture.waitUntil { decoder.waiting.count == 1 }
        stub.shows("two")
        store.show(["a"], side: 100, by: "page")
        #expect(decoder.waiting.count == 1)
        decoder.answer(width: 1)
        try await fixture.waitUntil { decoder.waiting.count == 1 && decoder.asked.count == 2 }
        #expect(store.picture("a") == nil)
        decoder.answer(width: 2)
        try await fixture.waitUntil { store.picture("a")?.width == 2 }
        store.show(["a"], side: 200, by: "page")
        try await fixture.waitUntil { decoder.waiting.count == 1 }
        #expect(store.picture("a")?.width == 2 && decoder.asked.map(\.side) == [100, 100, 200])
        stub.shows(nil)
        store.hide(by: "page")
        #expect(store.picture("a") == nil && stub.hidden == ["page"])
        decoder.answer(width: 3)
        try await Task.sleep(for: .milliseconds(50))
        #expect(store.picture("a") == nil && decoder.asked.count == 3)
    }
}

private final class WordedDesktops: Desktops, @unchecked Sendable {
    private let text = OSAllocatedUnfairLock<DesktopTile?>(initialState: nil)
    var tile: DesktopTile? { get { text.withLock { $0 } } set { text.withLock { $0 = newValue } } }

    override func tile(card: DesktopCard?, row: HostRow) -> DesktopTile? { tile ?? super.tile(card: card, row: row) }
}

private final class DesktopsApp: RokanCore.App, @unchecked Sendable {
    private let worded = OSAllocatedUnfairLock<WordedDesktops?>(initialState: nil)

    override func desktops() -> Desktops {
        worded.withLock {
            let desktops = $0 ?? WordedDesktops(unsafeFromHandle: super.desktops().uniffiCloneHandle())
            $0 = desktops
            return desktops
        }
    }
}
