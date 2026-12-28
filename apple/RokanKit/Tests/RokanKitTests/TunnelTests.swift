// Tests the dialog of the port forwards between two servers, the list with its inspector, and the list in the uninstall
// question. What the core decides is tested there; here it is whether the views show it and hand every answer back.
// fill takes a database that is only open to its own host, or a service open to everyone, which can also be reached
// over WireGuard.
import AppKit
import Carbon.HIToolbox
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension StoreScene {
    static func tunnels(_ scene: MockTunnelScene, at name: String = "prod-web-01", connected: [String] = ["prod-web-01", "prod-db-01"]) async throws -> StoreScene {
        let s = try await make(kind: TunnelApp.self)
        #expect(await s.fixture.app.mockTunnels(scene: scene))
        for host in connected { s.stores.sessions.connect(connection: try s.id(host)) }
        let manage = s.stores.manage
        manage.watch(try s.id(name))
        try await s.fixture.waitUntil(seconds: 8) { manage.snapshot.status == .available }
        manage.section = .firewall
        await manage.refresh()
        manage.showForwards(true)
        return s
    }

    var store: TunnelStore { fixture.model.tunnels }
    var list: HostForwardsView { store.forwards(stores.manage.snapshot.connection) }
    var sheet: NSWindow? { frame.attachedSheet }

    func row(_ target: String) -> HostForwardRow? { list.rows.first { $0.target == target } }

    func line(_ text: String) -> NSObject? {
        AX.all(in: frame).first { AX.get($0, "accessibilityRole") as? String == "AXButton" && AX.name($0).contains(text) }
    }

    func running() -> Bool { if case .running = store.form?.stage { true } else { false } }

    func fill(open: Bool = false) async throws {
        store.update { $0.open(connection: stores.manage.snapshot.connection) }
        let host = try id(open ? "prod-web-02" : "prod-db-01")
        for change in [TunnelChange.target(target: .host), .host(connection: host), .port(text: "5432")] { store.update { $0.edit(change: change) } }
        try await fixture.waitUntil(seconds: 8) { store.form?.services.isEmpty == false }
        store.update { $0.edit(change: open ? .service(address: nil, port: 8080) : .service(address: "127.0.0.1", port: 5432)) }
        try await fixture.waitUntil(seconds: 8) { store.form?.canContinue == true }
    }

    func option(_ via: TunnelVia) throws -> String {
        "tunnel-via-\(try #require(store.form?.vias.firstIndex { $0.change == .via(via: via) }))"
    }

    func texts(_ window: NSWindow?) -> String { window.map(AX.texts)?.joined(separator: "\n") ?? "" }
}

@MainActor @Suite(.serialized) struct TunnelTests {
    @Test(arguments: [true, false]) func theFormIsFilledAndConfirmed(works: Bool) async throws {
        let s = try await StoreScene.tunnels(works ? .fresh : .failing)
        defer { s.close() }
        s.store.update { $0.open(connection: s.stores.manage.snapshot.connection) }
        s.show(ForwardDialog())
        try await s.press("tunnel-target-2")
        try await s.until { s.element("tunnel-service").map(AX.enabled) == false }
        let host = try #require(s.store.form?.hosts.firstIndex { $0.text == "prod-db-01" })
        try await s.press("tunnel-host")
        try await s.press("tunnel-host-\(host)")
        try await s.type("443", into: "tunnel-port")
        try await s.press("tunnel-service")
        let service = try #require(s.store.form?.services.firstIndex { $0.name == "postgres" })
        try await s.press("tunnel-service-\(service)")
        try await s.until { s.element("tunnel-port-error") != nil && s.element("tunnel-next").map(AX.enabled) == false }
        try await s.until { s.element("tunnel-service").map(AX.value) == "5432 postgres 127.0.0.1" }
        try await s.type("15432", into: "tunnel-port")
        try await s.type("10.0.0.0/33", into: "tunnel-source")
        try await s.until { s.element("tunnel-source-error") != nil && s.element("tunnel-next").map(AX.enabled) == false }
        try await s.type("10.0.0.0/8", into: "tunnel-source")
        try await s.press("tunnel-next")
        try await s.until { s.element("tunnel-port") == nil && s.element("tunnel-next") != nil }
        guard case .confirm(let sides, let footer) = s.store.form?.stage else { return #expect(Bool(false)) }
        let shown = sides.map(\.title) + sides.flatMap(\.rows).map(\.text) + [footer ?? "?"]
        try await s.until { shown.allSatisfy(s.texts(s.frame).contains) }
        #expect(["15432", "10.0.0.0/8"].allSatisfy(sides[0].rows.map(\.text).joined().contains))
        #expect(sides[1].rows.map(\.text).joined().contains("5432"))
        try await s.press("tunnel-back")
        try await s.until { s.field("tunnel-port")?.stringValue == "15432" }
        try await s.press("tunnel-next")
        try await s.until { s.element("tunnel-port") == nil }
        try await s.press("tunnel-next")
        try await s.fixture.waitUntil(seconds: 20) {
            switch s.store.form?.stage {
            case .done: works
            case .failed: !works
            default: false
            }
        }
        #expect(s.recorder.calls.withLock { $0 }.isEmpty)
        try await s.press("tunnel-next")
        if works {
            try await s.fixture.waitUntil(seconds: 8) { s.store.form == nil && s.row("prod-db-01") != nil }
            let row = try #require(s.row("prod-db-01"))
            #expect([row.protocol, row.port, row.source, row.targetPort] == ["TCP", "15432", "10.0.0.0/8", "5432"])
        } else {
            try await s.until { s.recorder.calls.withLock { $0 } == ["retry"] }
        }
    }

    @Test func aLabelIsDrawnOnceForTheRowsThatShareIt() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let read = { (label: String) in AX.all(in: s.frame).count { AX.name($0).contains(label) || AX.value($0).contains(label) } }
        let drawn = { (labels: [String]) async throws -> Data in
            s.show(FactSections(sections: [FactSection(facts: labels.map { Fact(label: $0, text: "8080/TCP") })]).frame(width: 400))
            try await s.until { labels.allSatisfy { label in read(label) == labels.count { $0 == label } || label == " " } }
            s.commitFrame()
            let bitmap = try #require(s.hosting.bitmapImageRepForCachingDisplay(in: s.hosting.bounds))
            s.hosting.cacheDisplay(in: s.hosting.bounds, to: bitmap)
            return try #require(bitmap.tiffRepresentation)
        }
        let blank = try await drawn(["Open port", " "])
        let apart = try await drawn(["Open port", "Add forward"])
        let shared = try await drawn(["Open port", "Open port"])
        #expect(shared == blank && shared != apart)
    }

    @Test func aForwardOfTheFirewallEndsInItsQuestion() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        s.fixture.model.page = .manage
        s.store.update { $0.open(connection: s.stores.manage.snapshot.connection) }
        s.show(ForwardDialog())
        try await s.press("tunnel-target-1")
        try await s.press("tunnel-protocol-1")
        try await s.type("2201", into: "tunnel-port")
        try await s.type("10.0.3.8", into: "tunnel-address")
        try await s.type("22", into: "tunnel-to-port")
        try await s.until { s.element("tunnel-next").map(AX.enabled) == true }
        try await s.type("10.0.0", into: "tunnel-source")
        try await s.until { s.element("tunnel-source-error") != nil && s.element("tunnel-next").map(AX.enabled) == false }
        try await s.type("10.0.0.0/8", into: "tunnel-source")
        try await s.until { s.element("tunnel-next").map(AX.enabled) == true }
        s.show(Color.clear.modifier(ManagePresentation()).modifier(TunnelPresentation()))
        try await s.until { AX.find("tunnel-next", in: s.sheet).map(AX.enabled) == true }
        AX.press(try #require(AX.find("tunnel-next", in: s.sheet)))
        try await s.until { s.store.form == nil && s.stores.manage.firewallConfirmation != nil && AX.find("fw-confirm-confirm", in: s.sheet) != nil }
        let forward = Forward(protocol: .udp, port: 2201, source: "10.0.0.0/8", toAddress: "10.0.3.8", toPort: 22)
        #expect(s.stores.manage.firewallConfirmation?.change == .addForward(forward: forward))
    }

    @Test(arguments: [TunnelVia.wireGuard, .plain]) func aDisabledOptionSaysWhy(via: TunnelVia) async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        try await s.fill()
        s.show(ForwardDialog())
        let (off, on) = (try s.option(via), try s.option(.direct))
        try await s.until { s.element(off) != nil }
        let refused = try #require(s.element(off))
        #expect(!AX.enabled(refused) && s.element(on).map(AX.enabled) == true)
        let why = try #require(s.store.form?.vias.first { $0.change == .via(via: via) }?.note)
        #expect(AX.get(refused, "accessibilityHelp", legacy: "AXHelp") as? String == why)
    }

    @Test func anOptionIsChosenByWhatItIs() async throws {
        let s = try await StoreScene.tunnels(.fresh, connected: ["prod-web-01", "prod-web-02"])
        defer { s.close() }
        try await s.fill(open: true)
        s.show(ForwardDialog())
        for reversed in [false, true] {
            s.recorder.changes.withLock { $0.form = { if reversed { $0.vias.reverse() } } }
            s.store.update { _ in }
            for via in [TunnelVia.wireGuard, .plain, .direct] {
                try await s.press(try s.option(via))
                try await s.until { s.store.form?.vias.filter(\.selected).map(\.change) == [.via(via: via)] }
            }
        }
    }

    @Test func theWayNeedsNoTransport() async throws {
        let s = try await StoreScene.tunnels(.fresh, connected: ["prod-web-01", "prod-web-02"])
        defer { s.close() }
        try await s.fill(open: true)
        s.show(ForwardDialog())
        try await s.until { s.element("tunnel-transport-0") != nil && s.element("tunnel-way") != nil }
        try await s.press(try s.option(.wireGuard))
        try await s.until { s.element("tunnel-transport-0") == nil && s.element("tunnel-way").map(AX.enabled) == true }
        try await s.press("tunnel-way")
        try await s.press("tunnel-way-2")
        try await s.until { s.store.form?.ways.first(where: \.selected)?.change == .way(way: .target) }
        try await s.press(try s.option(.plain))
        try await s.until { s.element("tunnel-way") == nil }
    }

    @Test func theFormOffersOnlyWhatThereIs() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        try await s.fill()
        s.show(ForwardDialog())
        try await s.until { s.element("tunnel-way").map(AX.enabled) == true && s.element("tunnel-host").map(AX.enabled) == true }
        try await s.press("tunnel-protocol-0")
        #expect(s.store.form?.services.first(where: \.selected)?.name == "postgres")
        s.recorder.changes.withLock { $0.form = { $0.hosts[0].enabled = false; if !$0.ways.isEmpty { $0.ways[1].enabled = false } } }
        s.store.update { _ in }
        for menu in ["tunnel-way", "tunnel-host"] {
            let off = menu == "tunnel-way" ? 1 : 0
            try await s.press(menu)
            try await s.until { s.element("\(menu)-\(off)").map(AX.enabled) == false && s.element("\(menu)-\(1 - off)").map(AX.enabled) == true }
            try await s.press("\(menu)-\(1 - off)")
            try await s.until { s.element("\(menu)-0") == nil }
        }
        s.recorder.changes.withLock { $0.form = { $0.ways = []; $0.hosts = [] } }
        s.store.update { _ in }
        try await s.until { s.element("tunnel-way") == nil && s.element("tunnel-host").map(AX.enabled) == false }
    }

    @Test(arguments: [("test-worker-01", TunnelAction.installAgent), ("pi-lab", .updateAgent), ("nas-home", .connect)])
    func aHostThatIsNotReadyOffersTheWay(name: String, action: TunnelAction) async throws {
        let s = try await StoreScene.tunnels(.fresh, connected: ["prod-web-01"] + (action == .connect ? [] : [name]))
        defer { s.close() }
        let host = try s.id(name)
        s.store.update { $0.open(connection: s.stores.manage.snapshot.connection) }
        s.store.update { $0.edit(change: .target(target: .host)) }
        s.store.update { $0.edit(change: .host(connection: host)) }
        s.show(ForwardDialog())
        try await s.fixture.waitUntil(seconds: 8) { s.store.form?.missing?.action == action }
        try await s.until { s.element("tunnel-missing-action").map(AX.name) == s.store.form?.missing?.actionText }
        let call = action == .installAgent ? MockCall.agentInstall : MockCall.agentUpgrade
        let calls = s.fixture.app.mockCalls(call: call)
        if action != .connect { #expect(s.fixture.app.mockHold(call: call)) }
        try await s.press("tunnel-missing-action")
        if action == .connect {
            try await s.fixture.waitUntil(seconds: 8) { s.store.form?.services.isEmpty == false }
            try await s.until { s.element("tunnel-missing-action") == nil && s.element("tunnel-service").map(AX.enabled) == true }
        } else {
            try await s.fixture.waitUntil(seconds: 8) { s.store.form?.missing?.installing == true && s.fixture.app.mockCalls(call: call) > calls }
            #expect(s.store.form?.missing?.connection == host)
            #expect(s.fixture.app.mockRelease(call: call))
            guard action == .installAgent else { return }
            try await s.fixture.waitUntil(seconds: 8) { s.stores.monitor.agent(connection: host)?.state == .running }
        }
    }

    @Test func aHostThatWasNotReadCanBeAskedAgain() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        try await s.fill()
        let missing = TunnelMissing(connection: try s.id("prod-db-01"), text: "Unread", hint: nil, action: .retry, actionText: "Again", installing: false, failure: nil)
        s.recorder.changes.withLock { $0.form = { $0.missing = missing } }
        s.store.update { _ in }
        s.show(ForwardDialog())
        try await s.until { s.element("tunnel-missing").map(AX.value) == "Unread" && s.element("tunnel-missing-action").map(AX.name) == "Again" }
        try await s.press("tunnel-missing-action")
        #expect(s.recorder.calls.withLock { $0 } == ["retry"])
    }

    @Test(arguments: [TunnelTarget.thisHost, .address, .host]) func theNoteOfAForwardShowsOnce(target: TunnelTarget) async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        try await s.fill()
        s.store.update { $0.edit(change: .target(target: target)) }
        s.recorder.changes.withLock { $0.form = { $0.note = "Docker runs" } }
        s.store.update { _ in }
        s.show(ForwardDialog())
        try await s.until { s.element("tunnel-port") != nil && s.texts(s.frame).components(separatedBy: "Docker runs").count == 2 }
    }

    @Test func anOpenFormWaitsForTheFirewallPage() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        let manage = s.stores.manage
        s.store.update { $0.open(connection: manage.snapshot.connection) }
        for change in [TunnelChange.target(target: .address), .port(text: "2201"), .address(text: "10.0.3.8"), .toPort(text: "22")] {
            s.store.update { $0.edit(change: change) }
        }
        s.show(ForwardDialog())
        try await s.until { s.element("tunnel-next").map(AX.enabled) == true && s.element("tunnel-error") == nil }
        #expect(s.fixture.app.mockHold(call: "reachable"))
        manage.requestFirewall(.policy(direction: .in, action: .reject))
        manage.answerFirewall(try #require(manage.firewallConfirmation), accept: true)
        try await s.until { s.element("tunnel-next").map(AX.enabled) == false && s.element("tunnel-error") != nil }
        #expect(s.element("tunnel-error").map(AX.value) == s.store.form?.error)
        #expect(s.fixture.app.mockRelease(call: "reachable"))
        try await s.until { s.element("tunnel-next").map(AX.enabled) == true && s.element("tunnel-error") == nil }
    }

    @Test func aDeletionThatWaitsForTheOtherHostTurnsIntoTheQuestion() async throws {
        let s = try await StoreScene.tunnels(.list)
        defer { s.close() }
        try await s.fixture.waitUntil(seconds: 8) { s.row("prod-db-01") != nil }
        s.fixture.model.perform(try #require(s.row("prod-db-01")?.delete).action, on: s.stores.manage.snapshot.connection)
        try await s.until { if case .question = s.store.form?.stage { true } else { false } }
        s.recorder.changes.withLock { $0.form = { ($0.stage, $0.reading, $0.next) = (.reading, "Being read", nil) } }
        s.store.update { _ in }
        s.show(ForwardDialog())
        try await s.until { s.texts(s.frame).contains("Being read") && s.element("tunnel-back") != nil && s.element("tunnel-next") == nil }
        s.recorder.changes.withLock { $0.form = nil }
        s.store.update { _ in }
        try await s.until { s.element("tunnel-delete-confirm").map(AX.enabled) == true && s.element("tunnel-back") == nil }
    }

    @Test(arguments: [StepMark.complete, .failed]) func onlyAStepThatFailedIsDrawnAsAFailure(mark: StepMark) async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        try await s.fill()
        s.recorder.changes.withLock { $0.form = {
            let steps = [mark, .complete].map { OrderStep(title: "Step", mark: $0, detail: nil, deadline: nil) }
            $0.stage = .failed(steps: steps, failure: OrderFailure(title: "Ended", detail: nil), left: ["Something else was reverted"])
            $0.next = nil
        } }
        s.store.update { _ in }
        s.show(ForwardDialog())
        try await s.until { ["Ended", "Something else was reverted"].allSatisfy(s.texts(s.frame).contains) && s.element("tunnel-next") == nil }
        let theme = s.fixture.model.settings.theme
        try await s.until { s.hosting.draws(theme.nsColor(.statusOk)) }
        #expect(s.hosting.draws(theme.nsColor(.textAlert)) == (mark == .failed))
    }

    @Test(arguments: [true, false]) func aRunningSetupStaysUntilItIsCancelledOrLocked(cancelled: Bool) async throws {
        let s = try await StoreScene.tunnels(.slow)
        defer { s.close() }
        try await s.fill()
        let (model, stores) = (s.fixture.model, s.stores)
        model.page = .manage
        s.show(Shell(model: model, registry: ShortcutRegistry(), sessions: stores.sessions)
            .environment(stores.commands).environment(stores.files).environment(stores.documents).environment(stores.transfers).environment(stores.ai).environment(stores.activity))
        s.recorder.changes.withLock { $0.form = { form in
            guard case .running(let steps, nil) = form.stage else { return }
            form.stage = .running(steps: steps, slow: TunnelWait(title: "Slow", hint: "", facts: [], keepWaiting: "Wait"))
        } }
        s.store.update { _ = $0.next() }
        s.store.update { $0.start() }
        try await s.until { AX.find("tunnel-back", in: s.sheet) != nil && AX.find("dialog-close", in: s.sheet).map(AX.enabled) == false }
        let sheet = try #require(s.sheet)
        try await s.until { AX.find("tunnel-wait", in: sheet) != nil }
        AX.press(try #require(AX.find("tunnel-wait", in: sheet)))
        #expect(s.recorder.calls.withLock { $0 } == ["wait"])
        s.recorder.changes.withLock { $0.form = nil }
        s.store.update { _ in }
        try await s.until { AX.find("tunnel-wait", in: sheet) == nil }
        #expect(sheet.styleMask.contains(.docModalWindow))
        s.stores.manage.section = .services
        s.stores.manage.watch(try s.id("prod-db-01"))
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.snapshot.status == .available }
        model.page = .overview
        sheet.cancelOperation(nil)
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            sheet.sendEvent(try #require(NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: sheet.windowNumber,
                context: nil, characters: "\u{1B}", charactersIgnoringModifiers: "\u{1B}", isARepeat: false, keyCode: UInt16(kVK_Escape)
            )))
        }
        s.store.update { $0.close() }
        s.commitFrame()
        #expect(s.running() && s.sheet === sheet)
        if cancelled { AX.press(try #require(AX.find("tunnel-back", in: sheet))) } else {
            try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
            await s.fixture.app.lock()
        }
        try await s.fixture.waitUntil(seconds: 8) { s.store.form == nil && s.sheet == nil }
    }

    @Test func theSelectionLeadsTheInspectorAndOutlivesARefresh() async throws {
        let s = try await StoreScene.tunnels(.differs, connected: ["prod-web-01", "prod-db-01", "prod-web-02"])
        defer { s.close() }
        try await s.fixture.waitUntil(seconds: 8) { s.row("prod-db-01") != nil }
        s.show(HStack(spacing: 0) {
            VStack(spacing: 0) { FirewallPage() }
            ManageInspector().frame(width: 320)
        })
        let line = { s.line("prod-db-01") }
        try await s.until { line() != nil }
        #expect(!s.stores.manage.snapshot.detailShown)
        AX.press(try #require(line()))
        try await s.until { line().map(AX.selected) == true && s.element("tunnel-route") != nil }
        #expect(s.stores.manage.snapshot.detailShown)
        let detail = try #require(s.list.detail)
        #expect(([detail.title] + detail.sections.flatMap(\.facts).map(\.label)).allSatisfy(s.texts(s.frame).contains))
        let (key, place) = (try #require(s.row("prod-db-01")).key, s.list.rows.firstIndex(where: \.selected))
        var fw = try #require(s.stores.manage.firewall)
        fw.forwards.insert(Forward(protocol: .tcp, port: 81, source: nil, toAddress: nil, toPort: 80), at: 0)
        s.stores.manage.sampleFirewall(fw)
        #expect(s.list.rows.firstIndex(where: \.selected) != place && s.list.rows.filter(\.selected).map(\.key) == [key])
        try await s.until { line().map(AX.selected) == true && s.element("tunnel-route") != nil }
        await s.stores.manage.refresh()
        #expect(s.list.rows.filter(\.selected).map(\.key) == [key])

        AX.press(try #require(s.element("tunnel-route")))
        #expect(s.window.route != nil && s.window.route == detail.route)
        try await s.press("tunnel-delete")
        try await s.until { if case .question(_, .some) = s.store.form?.stage { true } else { false } }
        s.store.update { $0.close() }
        s.stores.manage.selectForward(try #require(s.list.rows.first).key)
        try await s.until { s.element("tunnel-delete") != nil && s.element("tunnel-route") == nil }
        try await s.press("tunnel-delete")
        try await s.until { s.stores.manage.firewallConfirmation != nil }
        s.stores.manage.firewallConfirmation = nil

        s.stores.manage.selectForward(try #require(s.row("prod-web-02")).key)
        try await s.fixture.waitUntil(seconds: 20) { s.list.detail?.banner?.button != nil }
        try await s.press("tunnel-banner-action")
        s.show(ForwardDialog())
        try await s.fixture.waitUntil(seconds: 8) { if case .confirm = s.store.form?.stage { true } else { false } }
        try await s.press("tunnel-next")
        try await s.fixture.waitUntil(seconds: 20) { if case .done = s.store.form?.stage { true } else { false } }
    }

    @Test(arguments: [("prod-web-01", false), ("prod-db-01", false), ("prod-db-01", true)])
    func aChangeOfTheFirewallHoldsDeletions(host: String, orphaned: Bool) async throws {
        let s = try await StoreScene.tunnels(orphaned ? .orphaned : .list, at: host)
        defer { s.close() }
        let (entry, manage) = (host == "prod-web-01", s.stores.manage)
        s.show(HStack(spacing: 0) {
            VStack(spacing: 0) { FirewallPage() }
            ManageInspector().frame(width: 320)
        })
        try await s.fixture.waitUntil(seconds: 8) { entry ? s.row("prod-db-01") != nil : s.list.incoming.first?.button != nil && s.list.banners.isEmpty != orphaned }
        if entry { manage.selectForward(try #require(s.row("prod-db-01")).key) }
        let deletions = ["fw-forward-add"] + (entry ? ["fw-forward-delete", "tunnel-delete"] : orphaned ? ["tunnel-banner-action", "tunnel-incoming-action"] : [])
        let others = entry ? ["fw-forward-route", "tunnel-route"] : orphaned ? [] : ["tunnel-incoming-action"]
        let enabled = { (ids: [String], on: Bool) in ids.allSatisfy { s.element($0).map(AX.enabled) == on } }
        try await s.until { enabled(deletions + others, true) }
        #expect(s.fixture.app.mockHold(call: "reachable"))
        manage.requestFirewall(.policy(direction: .in, action: .reject))
        manage.answerFirewall(try #require(manage.firewallConfirmation), accept: true)
        try await s.until { enabled(deletions, false) && enabled(others, true) }
        try await s.fixture.waitUntil(seconds: 8) { manage.verifying != nil }
        try await s.until { enabled(deletions, false) && enabled(others, true) }
        #expect(s.fixture.app.mockRelease(call: "reachable"))
        try await s.fixture.waitUntil(seconds: 8) { !manage.firewallBusy }
        try await s.until { enabled(deletions + others, true) }
    }

    @Test func theSelectedRowIsInView() async throws {
        let s = try await StoreScene.tunnels(.list)
        defer { s.close() }
        try await s.fixture.waitUntil(seconds: 8) { s.row("prod-db-01") != nil }
        var fw = try #require(s.stores.manage.firewall)
        fw.forwards = (1...80).map { Forward(protocol: .tcp, port: 20000 + $0, source: nil, toAddress: nil, toPort: 80) }
        s.stores.manage.sampleFirewall(fw)
        let visible = { (text: String) in s.line(text).map(AX.frame).map(s.frame.frame.contains) == true }
        s.stores.manage.selectForward(try #require(s.row("prod-db-01")).key)
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.until { visible("prod-db-01") && !visible("20001") }
        s.stores.manage.selectForward(try #require(s.list.rows.first).key)
        try await s.until { visible("20001") && !visible("prod-db-01") }
    }

    private struct Row: View {
        let current: Bool
        @FocusState private var acting: Bool

        var body: some View {
            ManageRow(id: 1, current: current, select: {}) { Text("Row") } actions: {
                Text("Act").focusable(interactions: .edit).focused($acting).accessibilityIdentifier("act").accessibilityValue(acting ? "acting" : "")
            }
        }
    }

    @Test func aRowShowsTheActionThatHasTheFocus() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        s.show(Row(current: true))
        try await s.until { s.element("act") != nil }
        s.frame.selectNextKeyView(nil)
        try await s.until { s.element("act").map(AX.value) == "acting" }
        s.show(Row(current: false))
        for _ in 0..<20 {
            try await Task.sleep(for: .milliseconds(10))
            s.commitFrame()
        }
        #expect(s.element("act").map(AX.value) == "acting")
        #expect(s.frame.makeFirstResponder(nil))
        try await s.until { s.element("act") == nil }
    }

    @Test func aListThatWasNotReadIsNotCalledEmpty() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.until { s.texts(s.frame).contains(L("ui-forwards-empty")) }
        s.recorder.changes.withLock { $0.list = { $0.error = "Unread" } }
        s.store.update { _ in }
        try await s.until { s.texts(s.frame).contains("Unread") && !s.texts(s.frame).contains(L("ui-forwards-empty")) }
    }

    @Test(arguments: [MockTunnelScene.list, .fresh]) func theNoteOfTheListIsThatOfTheModel(scene: MockTunnelScene) async throws {
        let s = try await StoreScene.tunnels(scene)
        defer { s.close() }
        try await s.until { (s.list.note != nil) == (scene == .list) }
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.until { s.texts(s.frame).contains(L("ui-fw-cloud")) }
        #expect(s.texts(s.frame).contains(L("ui-sec-masq")) == (scene == .list))
        s.recorder.changes.withLock { $0.list = { $0.note = "Of the model" } }
        s.store.update { _ in }
        try await s.until { s.texts(s.frame).contains("Of the model") && !s.texts(s.frame).contains(L("ui-sec-masq")) }
    }

    @Test func theTabIsThatOfTheModel() async throws {
        let s = try await StoreScene.tunnels(.list)
        defer { s.close() }
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.until { s.element("fw-forward-add") != nil }
        try await s.press("fw-rules")
        try await s.until { !s.list.shown && s.element("fw-forward-add") == nil }
        try await s.press("fw-forwards")
        try await s.press("fw-forward-add")
        #expect(s.store.form?.stage == .form)
    }

    @Test func aBannerTakesThePlaceOfTheRules() async throws {
        let s = try await StoreScene.tunnels(.orphaned, at: "prod-db-01")
        defer { s.close() }
        s.stores.manage.showForwards(false)
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.until { s.texts(s.frame).contains("sshd") }
        try await s.press("fw-forwards")
        try await s.fixture.waitUntil(seconds: 8) { s.element("tunnel-banner-action") != nil && !s.texts(s.frame).contains("sshd") }
        s.recorder.changes.withLock { $0.list = { list in
            var other = list.banners[0]
            (other.text, other.button) = ("Another tunnel", HostForwardButton(text: "Other", action: .delete(key: .tunnel(peer: "other", rule: nil))))
            list.banners.append(other)
        } }
        s.store.update { _ in }
        try await s.until { [s.list.banners[0].text, "Another tunnel"].allSatisfy(s.texts(s.frame).contains) }
    }

    @Test func aRowOfAnotherServerLeadsThere() async throws {
        let s = try await StoreScene.tunnels(.list, at: "prod-db-01")
        defer { s.close() }
        s.show(VStack(spacing: 0) { FirewallPage() })
        try await s.fixture.waitUntil(seconds: 8) { s.list.incoming.first?.button != nil }
        guard case .show(_, let key) = s.list.incoming.first?.button?.action else { return #expect(Bool(false)) }
        try await s.press("tunnel-incoming-action")
        let web = try s.id("prod-web-01")
        #expect(s.stores.manage.jump?.host == web && s.stores.manage.jump?.section == .firewall)
        s.fixture.model.page = .manage
        s.show(Color.clear.modifier(ManagePresentation()))
        try await s.fixture.waitUntil(seconds: 8) { s.stores.manage.snapshot.connection == web && s.list.rows.first(where: \.selected)?.key == key }
    }

    @Test func theQuestionHandsItsBoxToTheModel() async throws {
        let s = try await StoreScene.tunnels(.list)
        defer { s.close() }
        try await s.fixture.waitUntil(seconds: 8) { s.row("prod-db-01") != nil }
        let action = try #require(s.row("prod-db-01")?.delete).action
        guard case .delete(.tunnel(let peer, _)) = action else { return #expect(Bool(false)) }
        s.fixture.model.perform(action, on: s.stores.manage.snapshot.connection)
        s.show(ForwardDialog())
        let on = { if case .question(_, let box?) = s.store.form?.stage { box.on } else { nil } as Bool? }
        try await s.until { on() == true }
        try await s.press("tunnel-delete-too")
        try await s.until { on() == false }
        try await s.press("tunnel-delete-confirm")
        try await s.fixture.waitUntil(seconds: 8) { s.store.form == nil && s.row("prod-db-01") == nil }
        try await s.fixture.waitUntil(seconds: 8) { s.list.banners.map(\.button?.action) == [.delete(key: .tunnel(peer: peer, rule: nil))] }
    }

    @Test func theDialogKeepsItsButtonsInALowWindow() async throws {
        let s = try await StoreScene.tunnels(.fresh)
        defer { s.close() }
        s.window.size.height = 340
        let fits = { (button: String) in
            s.element(button).map(AX.frame).map { $0.height > 0 && $0.minY > s.frame.frame.midY - 170 } == true
        }
        try await s.fill()
        s.show(ForwardDialog())
        try await s.until { fits("tunnel-next") }
        s.store.update { _ = $0.next() }
        try await s.until { s.element("tunnel-port") == nil && fits("tunnel-next") }
    }

    @Test func theUninstallQuestionListsWhatStopsAndWhatStays() async throws {
        let s = try await StoreScene.tunnels(.wireGuard)
        defer { s.close() }
        let web = try s.id("prod-web-01")
        s.confirmer.answer = false
        await MonitorAgentRow.act(.uninstall, connection: web, store: s.stores.monitor, status: PickStatus(), confirmer: s.confirmer).value
        let question = try #require(s.confirmer.asked.last)
        #expect(question.stops.count == 2 && question.keeps.map(\.via) == ["WireGuard"])
        let texts = { (title: String?, lines: [HostForwardLine]) in [title ?? "?"] + lines.flatMap { [$0.port, $0.target, $0.via] } }
        let (stopping, staying) = (texts(question.stopsTitle, question.stops), texts(question.keepsTitle, question.keeps))
        s.show(try #require(DialogConfirmer.detail(question, theme: s.fixture.model.settings.theme)))
        try await s.until { (stopping + staying).allSatisfy(s.texts(s.frame).contains) }
        let kept = Confirmation(title: "", message: "", action: "", cancel: "", identifier: "", keepsTitle: question.keepsTitle, keeps: question.keeps)
        s.show(try #require(DialogConfirmer.detail(kept, theme: s.fixture.model.settings.theme)))
        try await s.until { staying.allSatisfy(s.texts(s.frame).contains) && !s.texts(s.frame).contains(stopping[0]) }

        s.frame.setContentSize(NSSize(width: 960, height: 420))
        let long = String(repeating: question.message + " ", count: 6)
        let stops = (1...12).map { HostForwardLine(port: "[2001:db8:85a3:8d3:1319:8a2e:370:7348]:\(20000 + $0)", target: "→ prod-db-01", via: "TLS") }
        let confirmer = DialogConfirmer(settings: s.fixture.model.settings) { s.frame }
        async let answer = confirmer.ask(Confirmation(title: question.title, message: long, action: question.action, cancel: question.cancel,
                                                      identifier: "long", warning: long, stopsTitle: question.stopsTitle, stops: stops))
        try await s.fixture.waitUntil { AX.find("long-cancel", in: s.sheet) != nil }
        let sheet = try #require(s.sheet)
        #expect(sheet.frame.height <= 420)
        #expect(["long-cancel", "long-confirm"].allSatisfy { AX.frame($0, in: sheet).map(sheet.frame.contains) == true })
        let tooltips = { sheet.contentView?.testDescendants.compactMap { ($0 as? TooltipTarget)?.text } ?? [] }
        try await s.fixture.waitUntil(laying: sheet.contentView) { stops.map(\.port).allSatisfy(tooltips().contains) }
        let list = { AX.find("stopped-forwards", in: sheet).map(AX.frame) ?? .zero }
        let visible = { (index: Int) in
            AX.all(in: sheet).first { AX.name($0).contains(stops[index].port) || AX.value($0).contains(stops[index].port) }.map(AX.frame).map(list().contains) == true
        }
        #expect(visible(0) && !visible(11))
        for _ in 0..<4 where !visible(11) {
            sheet.selectNextKeyView(nil)
            for _ in stops { try s.key(NSDownArrowFunctionKey, kVK_DownArrow, in: sheet) }
            try await Task.sleep(for: .milliseconds(100))
            sheet.contentView?.layoutSubtreeIfNeeded()
        }
        #expect(visible(11) && !visible(0))
        AX.press(try #require(AX.find("long-cancel", in: sheet)))
        #expect(await answer == .cancel)
    }
}
