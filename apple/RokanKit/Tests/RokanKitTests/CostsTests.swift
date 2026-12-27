// Tests that the costs page, its form, the host detail and the settings draw what the core reports and send every change
// back. The core computes and words all of it, so expectations come from its snapshots or from the mock's board.
// The core reminds only from nine in the morning on, so the notice is made here.
import AppKit
import Carbon.HIToolbox
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension StoreScene {
    static func costs(_ scene: MockCostScene = .board) async throws -> StoreScene {
        let made = try await make()
        #expect(await made.fixture.app.mockCosts(scene: scene))
        try await made.until { made.store.snapshot.loaded == (scene != .failed) }
        return made
    }

    static func cost(_ index: Int) -> String { "5c080000-0000-4000-8000-" + String(format: "%012x", index) }

    var store: CostsStore { stores.costs }
    var table: CostTableView? { hosting.testDescendants.lazy.compactMap { $0 as? CostTableView }.first }

    func cell<Cell: NSView>(_ column: String, _ row: Int, as type: Cell.Type = Cell.self) throws -> Cell {
        let table = try #require(table)
        return try #require(table.view(atColumn: table.column(withIdentifier: .init(column)), row: row, makeIfNecessary: true) as? Cell)
    }

    func row(_ name: String) throws -> Int {
        try #require(shownNames.firstIndex(of: name))
    }

    var shownNames: [String?] {
        store.snapshot.sections.flatMap { group -> [String?] in [nil] + (group.collapsed ? [] : group.rows.map(\.name)) }
    }

    func edit(_ changes: CostFormChange...) {
        for change in changes { store.update { $0.editForm(change: change) } }
    }

    func shown(_ id: String) -> NSObject? { AX.find(id, in: frame.attachedSheet) }

    func open(_ start: CostFormStart, showing ids: [String]) async throws {
        store.update { $0.openForm(start: start) }
        try await until { ids.allSatisfy { shown($0) != nil } }
    }

    func dismiss() async throws {
        store.update { $0.closeForm() }
        try await until { frame.attachedSheet == nil }
    }
}

private final class DueApp: RokanCore.App, @unchecked Sendable {
    override func noticeDiff(source: NoticeSource, shown: Bool) -> NoticeDiff {
        guard source == .cost else { return super.noticeDiff(source: source, shown: shown) }
        return NoticeDiff(post: [SystemNotice(id: "cost-due", serial: 1, title: "", subtitle: "", body: "")], withdraw: [])
    }
}

private final class CountedCosts: Costs, @unchecked Sendable {
    let reads = OSAllocatedUnfairLock(initialState: 0)

    override func state() -> CostsSnapshot {
        reads.withLock { $0 += 1 }
        return super.state()
    }
}

@MainActor @Suite(.serialized) struct CostsTests {
    @Test func typingReadsOnlyTheForm() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        let counted = CountedCosts(unsafeFromHandle: s.fixture.app.costs().uniffiCloneHandle())
        let bridge = ManualBridge()
        let store = CostsStore(costs: counted, bridge: bridge.bridge)
        store.update { $0.openForm(start: .host(connection: nil)) }
        let before = counted.reads.withLock { $0 }
        for name in ["a", "ab", "abc"] {
            store.update { $0.editForm(change: .name(text: name)) }
            bridge.notify(.costs)
            #expect(store.form?.name == name)
        }
        #expect(counted.reads.withLock { $0 } == before)
        store.update { $0.show(scope: .domains) }
        #expect(store.snapshot.scope == .domains && counted.reads.withLock { $0 } == before + 1)
    }

    @Test func tableFollowsTheSnapshot() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage())
        let expected = { s.store.snapshot.sections.reduce(0) { $0 + 1 + ($1.collapsed ? 0 : $1.rows.count) } }
        try await s.until { s.table?.numberOfRows == expected() && s.element("costs-summary") != nil }
        let table = try #require(s.table)
        let first = try #require(s.store.snapshot.sections.first)
        let row = try #require(first.rows.first)
        #expect(row.name == "old-project.net")
        let name: CostNameCell = try s.cell("name", 1)
        #expect(name.label.stringValue == row.name)
        for text in [row.name, row.due.text, row.left.text, row.price.text] { #expect(name.label.spoken?.contains(text) == true) }
        let price: TextCell = try s.cell("price", 1)
        #expect(price.label.stringValue == row.price.text && price.label.alignment == .right)
        let left: TextCell = try s.cell("left", 1)
        #expect(left.label.textColor == s.fixture.model.settings.theme.nsColor(row.left.tone.color))

        table.selectRowIndexes([1], byExtendingSelection: false)
        try await s.until { s.store.snapshot.detail?.id == row.id }
        s.store.update { $0.toggle(section: first.section) }
        try await s.until { table.numberOfRows == expected() }
        #expect(s.store.snapshot.sections.first?.collapsed == true && s.store.snapshot.detail == nil)
        s.store.update { $0.toggle(section: first.section) }
        try await s.until { table.selectedRow == 1 }
        #expect(s.store.snapshot.detail?.id == row.id)
        s.store.update { $0.show(scope: .unrecorded) }
        try await s.until { s.table == nil }
        s.store.update { $0.show(scope: .all) }
        try await s.until { s.table?.selectedRow == 1 }
        #expect(s.store.snapshot.detail?.id == row.id)
        s.store.update { $0.setSort(column: "name", ascending: false) }
        let resorted = try #require(s.table)
        try await s.until {
            let names = s.shownNames
            return names.count == resorted.numberOfRows && names.indices.allSatisfy { index in
                names[index] == nil || (try? s.cell("name", index, as: CostNameCell.self))?.label.stringValue == names[index]
            }
        }
        s.store.update { $0.setFilter(text: "nothing like this") }
        try await s.until { s.table == nil }
        try await s.press("costs-clear-filter")
        try await s.until { s.table != nil }
        #expect(s.store.snapshot.filter.isEmpty)
    }

    @Test(arguments: [false, true]) func foldingMovesOnlyTheRowsOfTheGroup(reduced: Bool) async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage().environment(\._accessibilityReduceMotion, reduced))
        let total = s.shownNames.count
        try await s.until { s.table?.numberOfRows == total && s.table?.view(atColumn: 0, row: 0, makeIfNecessary: false)?.layer != nil }
        let (table, sections) = (try #require(s.table), s.store.snapshot.sections)
        let count = try #require(sections.first).rows.count
        let last = try #require(sections.last?.rows.last)
        s.store.update { $0.select(id: last.id) }
        try await s.until { table.selectedRow == total - 1 }
        table.scrollRowToVisible(0)
        let header = try #require(table.view(atColumn: 0, row: 0, makeIfNecessary: false) as? SectionCell)
        let below = try #require(table.view(atColumn: 0, row: count + 1, makeIfNecessary: false))
        func animates(_ key: String, _ view: NSView?) -> Bool {
            ([view] + (view?.testDescendants ?? [])).contains { $0?.layer?.animation(forKey: key) != nil }
        }
        for open in [false, true, false, true] {
            let rows = total - (open ? 0 : count)
            header.onToggle?()
            try await s.until { table.numberOfRows == rows }
            #expect(animates("turn", header) == !reduced)
            #expect(animates("expand", table.rowView(atRow: 1, makeIfNecessary: false)) == (open && !reduced))
            #expect(table.selectedRow == rows - 1 && s.store.snapshot.detail?.id == last.id)
            #expect(header.toggle.accessibilityLabel() == L(open ? "ui-group-collapse" : "ui-group-expand"))
        }
        try await s.until { !animates("turn", header) && !animates("expand", table) }
        #expect(table.view(atColumn: 0, row: count + 1, makeIfNecessary: false) === below)
        let names = (0..<total).map { (table.view(atColumn: 0, row: $0, makeIfNecessary: true) as? CostNameCell)?.label.stringValue }
        #expect(names == s.shownNames)
    }

    @Test func aRecordThatMovesDoesNotTakeTheListAlong() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage().frame(height: 300))
        try await s.until { s.table.map { $0.numberOfRows > 8 && $0.visibleRect.height > 0 } == true }
        let table = try #require(s.table)
        s.store.update { $0.setSort(column: "name", ascending: true) }
        let moving = try #require(s.store.snapshot.sections.first { $0.rows.count > 2 }?.rows.first)
        s.store.update { $0.select(id: moving.id) }
        let before = try s.row(moving.name)
        try await s.until { table.selectedRow == before }
        table.scrollRowToVisible(table.numberOfRows - 1)
        let place = table.visibleRect.minY
        #expect(place > 0)
        s.store.update { $0.setSort(column: "name", ascending: false) }
        let after = try s.row(moving.name)
        try #require(after != before)
        try await s.until { table.selectedRow == after }
        #expect(table.visibleRect.minY == place && !table.visibleRect.contains(table.rect(ofRow: 1)))
        s.store.update { $0.select(id: $0.state().sections[0].rows[0].id) }
        try await s.until { table.selectedRow == 1 && table.visibleRect.contains(table.rect(ofRow: 1)) }
    }

    @Test func anotherRecordStartsAtTheTopOfItsDetail() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostDetailPanel().frame(width: 300, height: 200))
        s.store.update { $0.select(id: StoreScene.cost(7)) }
        let scroll = { s.hosting.testDescendants.lazy.compactMap { $0 as? NSScrollView }.first }
        try await s.until { scroll().map { ($0.documentView?.frame.height ?? 0) > $0.contentSize.height + 40 } == true }
        let first = try #require(scroll())
        first.contentView.scroll(to: NSPoint(x: 0, y: 40))
        first.reflectScrolledClipView(first.contentView)
        try await s.until { first.contentView.bounds.minY == 40 }
        s.store.update { $0.setSort(column: "name", ascending: false) }
        s.commitFrame()
        #expect(scroll() === first && first.contentView.bounds.minY == 40)
        s.store.update { $0.select(id: StoreScene.cost(1)) }
        try await s.until { s.element("cost-detail-name").map(AX.value) == "hk-relay" && scroll()?.contentView.bounds.minY == 0 }
    }

    @Test func rowsAnswerKeysAndOfferTheirMenu() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage())
        try await s.until { s.table.map { $0.numberOfRows > 2 } == true }
        let table = try #require(s.table)
        table.selectRowIndexes([try s.row("hk-relay")], byExtendingSelection: false)
        try await s.until { s.store.snapshot.detail?.id == StoreScene.cost(1) }
        s.frame.makeFirstResponder(table)
        try s.key(NSCarriageReturnCharacter, kVK_Return)
        #expect(s.store.form?.kind == .host && s.store.form?.name == "hk-relay")
        s.store.update { $0.closeForm() }

        let menu = try #require(table.actionSource)
        menu.delegate?.menuNeedsUpdate?(menu)
        #expect(menu.items.filter { !$0.isSeparatorItem }.map(\.title) == [L("ui-costs-renew"), L("ui-costs-edit"), L("ui-costs-delete")])

        let title = s.store.deletion(StoreScene.cost(1))?.title
        try s.key(NSDeleteCharacter, kVK_Delete)
        try await s.until { !s.store.snapshot.sections.flatMap(\.rows).contains { $0.id == StoreScene.cost(1) } }
        #expect(s.confirmer.asked.map(\.title) == [title])
    }

    @Test(arguments: [(MockCostScene.empty, "costs-empty"), (.failed, "costs-failed")])
    func aPageWithoutRecordsSaysWhy(scene: MockCostScene, id: String) async throws {
        let s = try await StoreScene.costs(scene)
        defer { s.close() }
        s.show(CostsPage())
        try await s.until { s.element(id) != nil }
        #expect(s.table == nil)
        if scene == .empty {
            try await s.press("costs-empty-domains")
            #expect(s.store.form?.kind == .domains)
        }
    }

    @Test func hostsWithoutARecordAreAddedFromTheirList() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage())
        s.store.update { $0.show(scope: .unrecorded) }
        let host = try #require(s.store.snapshot.unrecorded.first)
        try await s.press("cost-add-\(host.connection)")
        #expect(s.store.form?.hosts.filter(\.chosen).map(\.connection) == [host.connection])
        s.store.update { $0.setFilter(text: "nothing like this") }
        try await s.press("costs-clear-filter")
        try await s.until { s.element("cost-add-\(host.connection)") != nil }
        #expect(s.store.snapshot.scope == .unrecorded)
    }

    @Test func theCountsAreSpoken() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage())
        try await s.until { s.element("costs-show-all") != nil && s.element("costs-show-todo") != nil }
        let snapshot = s.store.snapshot
        #expect(s.element("costs-show-all").map(AX.name) == "\(L("costs-scope-all")) \(snapshot.total)")
        #expect(s.element("costs-show-todo").map(AX.name) == "\(L("ui-costs-todo")) \(snapshot.todo)")
    }

    @Test func aSumThatDoesNotFitIsWholeInItsTooltip() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        try await s.fixture.model.settings.setCostCurrency(nil)
        s.show(CostSummary().frame(width: 420))
        let tips = { s.hosting.testDescendants.compactMap { ($0 as? TooltipTarget)?.text } }
        let longest = { s.store.snapshot.summary.map(\.value).max { $0.count < $1.count } ?? "" }
        try await s.until { longest().count > 24 && tips().contains(longest()) }
    }

    @Test func sheetsForEveryKind() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(Color.clear.modifier(CostsPresentation()))
        try await s.open(.host(connection: nil), showing: ["cost-hosts", "cost-name", "cost-vendor", "cost-amount", "cost-cycle", "cost-due", "cost-auto-renew"])
        #expect(s.shown("cost-form-save").map(AX.enabled) == s.store.form?.canSave)
        s.edit(.cycle(cycle: .usage))
        try await s.until { s.shown("cost-due") == nil && s.shown("cost-auto-renew") == nil }
        s.edit(.cycle(cycle: .custom), .every(text: "0"), .left(field: .every))
        try await s.until { s.shown("cost-every") != nil && s.shown("cost-every-error") != nil && s.shown("cost-due") != nil }
        try await s.dismiss()

        try await s.open(.edit(id: StoreScene.cost(7)), showing: ["cost-source-registry", "cost-published"])
        AX.press(try #require(s.shown("cost-source-manual")))
        try await s.until { s.shown("cost-due") != nil && s.shown("cost-published") == nil }
        #expect(s.store.form?.source == .manual)
        try await s.dismiss()

        try await s.open(.renew(id: StoreScene.cost(1)), showing: ["cost-due", "cost-amount", "cost-form-save"])
        #expect(s.shown("cost-vendor") == nil && s.shown("cost-amount").map(AX.name) == s.store.form?.amountLabel)
        let due = s.store.snapshot.sections.flatMap(\.rows).first { $0.id == StoreScene.cost(1) }?.due
        AX.press(try #require(s.shown("cost-form-save")))
        try await s.until { s.store.form == nil && s.frame.attachedSheet == nil }
        #expect(s.store.snapshot.sections.flatMap(\.rows).first { $0.id == StoreScene.cost(1) }?.due != due)
    }

    @Test func theCalendarOfALowSheetIsWholeAndPicksADay() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(Color.clear.modifier(CostsPresentation()))
        try await s.open(.renew(id: StoreScene.cost(1)), showing: ["cost-due-calendar"])
        let sheet = try #require(s.frame.attachedSheet)
        s.edit(.due(text: "2028-2-3"))
        try await s.until { s.shown("cost-due").map(AX.value) == "2028-2-3" }
        AX.press(try #require(s.shown("cost-due-calendar")))
        let days = calendarMonth(year: 2028, month: 2).days.map(\.date)
        let main = s.frame.contentRect(forFrameRect: s.frame.frame)
        try await s.until { days.allSatisfy { AX.frame("cost-due-\($0)", in: sheet).map { !$0.isEmpty && main.contains($0) } == true } }
        let panel = try #require(sheet.childWindows?.first)
        #expect(!sheet.frame.contains(try #require(AX.frame("cost-due-\(days[41])", in: sheet))))
        #expect(s.shown("cost-due-2028-02-03").map(AX.selected) == true)

        let click = { (id: String) in
            let place = try #require(AX.frame(id, in: sheet))
            let point = panel.convertPoint(fromScreen: NSPoint(x: place.midX, y: place.midY))
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                panel.sendEvent(try #require(NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                    windowNumber: panel.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: type == .leftMouseUp ? 0 : 1
                )))
            }
        }
        try click("cost-due-next")
        try await s.until { s.shown("cost-due-2028-04-08") != nil }
        try click("cost-due-2028-04-08")
        try await s.until { s.store.form?.due == "2028-04-08" && sheet.childWindows?.isEmpty != false }

        AX.press(try #require(s.shown("cost-due-calendar")))
        try await s.until { s.shown("cost-due-month") != nil }
        try s.key(27, kVK_Escape, in: try #require(sheet.childWindows?.first))
        try await s.until { sheet.childWindows?.isEmpty != false }
        #expect(s.store.form != nil && s.frame.attachedSheet === sheet)
    }

    @Test func returnPicksFromAnOpenMenuInsteadOfSaving() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(Color.clear.modifier(CostsPresentation()))
        try await s.open(.host(connection: nil), showing: ["cost-cycle", "cost-form-save"])
        s.edit(.name(text: "new"), .amount(text: "5"), .due(text: "2099-05-04"), .cycle(cycle: .custom), .every(text: "2"), .unit(unit: .month))
        try await s.until { s.store.form?.canSave == true && s.shown("cost-form-save").map(AX.enabled) == true && s.shown("cost-unit") != nil }
        let sheet = try #require(s.frame.attachedSheet)
        AX.press(try #require(s.shown("cost-unit")))
        try await s.until { s.shown("ui-costs-unit-year") != nil && sheet.firstResponder === sheet.contentView }
        #expect(sheet.childWindows?.isEmpty != false)
        try s.key(NSDownArrowFunctionKey, kVK_DownArrow, in: sheet)
        try s.key(13, kVK_Return, in: sheet)
        try await s.until { s.shown("ui-costs-unit-year") == nil }
        try await s.until { s.store.form?.unit == .year }
        #expect(s.store.form?.saving == false)
        try s.key(13, kVK_Return, in: sheet)
        try await s.until { s.store.form == nil }
    }

    @Test func aRefusalStaysInViewBelowManyDomains() async throws {
        let s = try await StoreScene.costs(.adding)
        defer { s.close() }
        s.show(Color.clear.modifier(CostsPresentation()))
        try await s.open(.domains, showing: ["cost-domains"])
        let names = (0..<40).map { "shop\($0).example.net" }
        s.edit(.domains(text: names.joined(separator: "\n")), .left(field: .domains), .amount(text: "5"))
        try await s.until { s.store.form.map { $0.results.count == 1 || $0.results.count == names.count } == true && s.store.form?.canSave == true }
        s.fixture.app.mockFailNext(call: "save_costs")
        s.store.update { $0.saveForm() }
        try await s.until { s.store.form?.error != nil && s.shown("cost-form-error") != nil }
        let (error, save) = (try #require(s.shown("cost-form-error").map(AX.frame)), try #require(s.shown("cost-form-save").map(AX.frame)))
        #expect(abs(error.midY - save.midY) < save.height && error.maxX <= save.minX)
    }

    @Test func domainsAreLookedUpAndLeftOut() async throws {
        let s = try await StoreScene.costs(.adding)
        defer { s.close() }
        s.show(Color.clear.modifier(CostsPresentation()))
        try await s.open(.domains, showing: ["cost-domains"])
        s.edit(.domains(text: "example.net\nexample.io"), .left(field: .domains))
        try await s.until { s.store.form?.results.map(\.busy) == [false, true] }
        try await s.until { s.shown("cost-result-example.net") != nil && s.shown("cost-result-example.io") != nil }
        for result in try #require(s.store.form).results {
            #expect((s.shown("cost-remove-\(result.name)") != nil) == result.removable)
            #expect((s.shown("cost-date-\(result.name)") != nil) == (result.date != nil))
        }
    }

    @Test func inspectorShowsCosts() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        let (recorded, other) = (Fixture.Showcase.hosts[0], Fixture.Showcase.hosts[2])
        s.show(VStack {
            HostCostsSection(connection: recorded, expanded: .constant(true))
            HostCostsSection(connection: other, expanded: .constant(true))
        })
        let entry = try #require(s.store.host(recorded)?.entries.first)
        try await s.until { s.element("host-detail-cost-\(entry.id)-0") != nil && s.element("host-detail-cost-add") != nil }
        try await s.press("host-detail-cost-edit-\(entry.id)")
        #expect(s.store.form?.hosts.contains { $0.connection == recorded && $0.chosen } == true)
        s.store.update { $0.closeForm() }
        try await s.press("host-detail-cost-add")
        #expect(s.store.form?.hosts.filter(\.chosen).map(\.connection) == [other])
    }

    @Test func theInspectorOffersNothingUntilTheCostsWereRead() async throws {
        let s = try await StoreScene.costs(.failed)
        defer { s.close() }
        s.show(VStack {
            HostCostsSection(connection: Fixture.Showcase.hosts[2], expanded: .constant(true))
            Color.clear.accessibilityElement().accessibilityIdentifier("below")
        })
        try await s.until { s.element("below") != nil }
        #expect(s.element("host-detail-cost-add") == nil)
    }

    @Test func aRecordSavedForAHostShowsInTheOverview() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        let host = Fixture.Showcase.hosts[2]
        let expires = { s.stores.hosts.hosts.row(id: host)?.expires }
        #expect(expires() == nil)
        s.show(HostCostsSection(connection: host, expanded: .constant(true)))
        s.store.update { $0.openForm(start: .host(connection: host)) }
        s.edit(.amount(text: "5"), .due(text: "2099-05-04"))
        s.store.update { $0.saveForm() }
        try await s.until { s.store.form == nil && expires() != nil }
        let entry = try #require(s.store.host(host)?.entries.first)
        try await s.until { s.element("host-detail-cost-\(entry.id)-0") != nil }
    }

    @Test func costSettings() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsSection(rows: SettingsRows()))
        let settings = s.fixture.model.settings
        let on = settings.snapshot.costLookup
        try await s.press("settings-cost-lookup")
        try await s.until { settings.snapshot.costLookup == !on }
        try await s.press("settings-cost-reminder")
        try await s.press("settings-cost-reminder-off")
        try await s.until { settings.snapshot.costReminder == nil && AX.texts(in: s.frame).contains(labelCount(id: "ui-costs-reminder-hint", n: 0)) }
        try await s.press("settings-cost-currency")
        try await s.press("settings-cost-currency-none")
        try await s.until { settings.snapshot.costCurrency == CostCurrency.none }
    }

    @Test func aCostNoticeIsPostedAndLeadsToThePage() async throws {
        let fixture = try await Fixture.make(Fixture.showcase, kind: DueApp.self)
        defer { fixture.model.shutdown() }
        var posted: [String] = []
        let bridge = ManualBridge()
        NoticePoster(app: fixture.app, post: { posted.append($0.id) }, withdraw: { _ in }).watch(bridge.bridge) { false }
        bridge.notify(.costs)
        #expect(posted == ["cost-due"])
        #expect(fixture.model.noticeRoute("cost-due") == .cost)
    }

    @Test func longNamesGiveWayToTheMarkAndTheHosts() async throws {
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let cell = CostNameCell(identifier: CostNameCell.reuse)
        cell.frame = NSRect(x: 0, y: 0, width: 216, height: 32)
        let plain = CostText(text: "", tone: .plain)
        cell.show(CostRow(id: "1", kind: .host, name: String(repeating: "long-name-", count: 9), hosts: "3", vendor: "", price: plain, monthly: "",
                          due: plain, left: plain, renewal: "", action: nil, actions: [], mark: "mark"), theme: theme)
        cell.layoutSubtreeIfNeeded()
        #expect(cell.label.frame.width < cell.label.intrinsicContentSize.width)
        #expect(cell.subviews.allSatisfy { $0.frame.maxX <= cell.bounds.maxX })
    }

    @Test func amountsAreNeverCut() async throws {
        let s = try await StoreScene.costs()
        defer { s.close() }
        s.show(CostsPage())
        s.store.update { $0.openForm(start: .host(connection: nil)) }
        s.edit(.name(text: "big"), .amount(text: "999999999"), .cycle(cycle: .twoYears), .due(text: "2099-05-04"))
        s.store.update { $0.saveForm() }
        try await s.until { s.store.form == nil && s.table?.numberOfRows == s.shownNames.count && s.shownNames.contains("big") }
        let row = try s.row("big")
        try await s.until {
            guard let price = try? s.cell("price", row, as: TextCell.self) else { return false }
            return price.label.stringValue.contains("999,999,999") && price.label.intrinsicContentSize.width <= price.label.frame.width
        }
        let theme = s.fixture.model.settings.theme
        var columns = TableLayout.merge(s.store.snapshot.columns, [])
        let index = try #require(columns.firstIndex { $0.id == "price" })
        let widths = CostWidths()
        let widened = { widths.widened(columns, costs: s.store.snapshot, theme: theme)[index] }
        let least = widened().def.minWidth
        #expect(least > columns[index].def.defaultWidth && widened().width == least)
        columns[index].width = 90
        #expect(widened().width == least)
        columns[index].width = least + 40
        #expect(widened().width == least + 40)
    }

    @Test func pageShowsCosts() async throws {
        let s = try await ShellScene.make(page: .costs)
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        #expect(s.panels(.costs).map(\.id) == ["costs-filter"])
        try await s.until { AX.find("costs-table", in: s.frame) != nil && AX.find("costs-scope-domains", in: s.frame) != nil }
        let costs = s.stores.costs
        costs.update { $0.show(scope: .domains) }
        try await s.until { AX.find("costs-title", in: s.frame).map(AX.value) == costs.snapshot.title }
        costs.update { $0.select(id: StoreScene.cost(7)) }
        #expect(s.panels(.costs).last?.summary == "example.com")
        try await s.until { AX.find("cost-detail-name", in: s.frame) != nil && AX.find("cost-registry-0", in: s.frame) != nil }
    }
}
