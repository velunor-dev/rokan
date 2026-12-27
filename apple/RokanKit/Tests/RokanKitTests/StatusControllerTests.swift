// Tests menu bar behavior through a mounted offscreen panel as mock state changes.
// The language switch runs in a child process (see Fixture.swift).
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor private final class TrayScene {
    let fixture: Fixture
    let stores: Stores
    let host: TestStatusHost
    var focused: [String] = []
    var raised: [AppPage?] = []
    var quitPresented: [Bool] = []
    var locks = 0
    var starts: [String] = []
    var stops: [String] = []
    var busy = false
    lazy var controller: StatusController = StatusController(host: host, model: fixture.model, stores: stores, actions: TrayActions(
        focus: { [unowned self] in focused.append($0) },
        raise: { [unowned self] in raised.append($0) },
        lock: { [unowned self] in locks += 1 },
        quit: { [unowned self] in quitPresented.append(host.isPresented) },
        startForward: { [unowned self] id in
            #expect(controller.trayStarts.contains(id))
            starts.append(id)
            _ = await stores.forwards.start(id)
        },
        stopForward: { [unowned self] id in
            #expect(!controller.trayStarts.contains(id))
            stops.append(id)
            Task { [stores] in await stores.forwards.stop(id) }
        },
        busyQuitting: { [weak self] in self?.busy ?? true }
    ))

    init(_ scenario: MockScenario = Fixture.populated, waitForForwards: (TrayScene) async throws -> Void = { scene in
        try await scene.fixture.waitUntil { scene.stores.tray.snapshot.forwards.count == 8 }
    }) async throws {
        (fixture, stores) = try await Fixture.stores(scenario)
        host = TestStatusHost()
        _ = controller
        if scenario == .showcase {
            do {
                try await waitForForwards(self)
            } catch {
                close()
                throw error
            }
        }
    }

    func close() {
        host.close()
        fixture.model.shutdown()
    }

    func toggle() { host.clicked?() }

    func password() async throws {
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        try await fixture.waitUntil { self.fixture.model.lock.password }
    }

    func download() async throws {
        let place = try await fixture.opened(stores, host: Fixture.Showcase.hosts[0])
        let file = try fixture.fileID(stores.files, named: "notes.txt")
        let directory = FileManager.default.temporaryDirectory.appending(path: "rokan-tray-test").path
        try await stores.transfers.download(at: place, rows: [file], to: directory).get()
        try await fixture.waitUntil { self.fixture.app.mockTransfers() == 1 }
    }
}

@MainActor @Suite(.serialized) struct StatusControllerTests {
    @Test func failedInitializationClosesWindowRestoresAXAndShutsDownModel() async throws {
        var scene: TrayScene?
        var observer: NSObjectProtocol?
        let closed = Box(false)
        defer {
            if let observer { NotificationCenter.default.removeObserver(observer) }
            if !closed.value { scene?.close() }
        }
        do {
            _ = try await TrayScene(.showcase) { initializing in
                scene = initializing
                #expect(AX.enhanced)
                observer = NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification,
                                                                  object: initializing.host.window, queue: .main) { _ in
                    MainActor.assumeIsolated { closed.value = true }
                }
                _ = initializing.stores.sessions.openLocal()
                try await initializing.fixture.waitUntil(seconds: 0) { false }
            }
            Issue.record("Expected the forward-list wait to time out")
        } catch is Fixture.TimedOut {}
        let failed = try #require(scene)
        #expect(closed.value)
        #expect(failed.fixture.app.sessions().state().sessions.isEmpty)
    }

    @Test func iconFollowsTrayState() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        func matches(_ icon: TrayIcon, _ key: String) -> Bool {
            s.host.image == TrayIconImage.image(for: icon) && s.host.labels.last == L(key)
        }
        #expect(matches(.normal, "ui-tray-label"))
        try await s.password()
        let id = s.stores.sessions.connect(connection: try await s.fixture.firstConnectionID)
        try await s.fixture.waitUntil { s.stores.tray.snapshot.sessions.first?.status == .connected }
        let name = try #require(s.stores.tray.snapshot.sessions.first?.name)
        s.fixture.app.sessions().setWatched(on: false)
        #expect(s.fixture.app.mockFeed(session: id, bytes: Data([7])))
        try await s.fixture.waitUntil { matches(.attention, "ui-tray-label-attention") }
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { matches(.locked, "ui-tray-label-locked") }
        #expect(!s.host.labels.contains { $0.contains(name) })
    }

    @Test func iconStepsAsideOnlyWhilePinnedHostsAreShown() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        try await s.password()
        #expect(s.host.isVisible)
        let id = try await s.fixture.firstConnectionID
        try await s.stores.pins.pin(id).get()
        try await s.fixture.waitUntil { !s.host.isVisible }
        try await s.stores.pins.setHideWhenLocked(true).get()
        s.fixture.lockUnseen()
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.host.isVisible }
        await s.fixture.model.unlock(password: "pw")
        try await s.fixture.waitUntil { !s.host.isVisible }
        try await s.stores.pins.setHideDefault(false).get()
        try await s.fixture.waitUntil { s.host.isVisible }
        try await s.stores.pins.setHideDefault(true).get()
        try await s.fixture.waitUntil { !s.host.isVisible }
        try await s.stores.pins.unpin(id).get()
        try await s.fixture.waitUntil { s.host.isVisible }
    }

    @Test func clickTogglesThePanel() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        s.toggle()
        #expect(s.host.isPresented && s.host.cornerAlpha == 0)
        s.toggle()
        #expect(!s.host.isPresented)
    }

    @Test func lockDismissesThePanel() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        try await s.password()
        s.toggle()
        try #require(s.host.isPresented)
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.fixture.model.lock.locked && !s.host.isPresented }
    }

    @Test func lockUnseenStillShowsLockedPanel() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        try await s.password()
        let id = s.stores.sessions.openLocal()
        s.fixture.lockUnseen()
        #expect(!s.fixture.model.lock.locked)
        s.toggle()
        #expect(s.host.texts.contains(L("ui-lock-title")))
        #expect(s.host.element("tray-session-\(id)") == nil)
    }

    @Test func staleRowRefusesActionAfterUnseenLock() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        try await s.password()
        let id = s.stores.sessions.openLocal()
        s.toggle()
        let row = try #require(s.host.element("tray-session-\(id)"))
        s.fixture.lockUnseen()
        AX.press(row)
        #expect(s.focused.isEmpty && s.raised.isEmpty)
        #expect(!s.host.isPresented)
    }

    @Test func lockedPanelShowsNoNames() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        try await s.password()
        try await s.download()
        let snapshot = s.fixture.app.tray().state()
        let names = snapshot.sessions.map(\.name) + snapshot.forwards.map(\.name) + [snapshot.transfersSummary]
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.fixture.model.lock.locked }
        s.toggle()
        #expect(s.host.texts.contains(L("ui-lock-title")))
        #expect(names.filter { !$0.isEmpty }.allSatisfy { name in !s.host.texts.contains { $0.contains(name) } })
        #expect(s.host.element("tray-lock") == nil && s.host.element("tray-count") == nil)
        #expect(s.host.element("tray-mcp") == nil)
        try s.host.press("tray-open")
        #expect(s.raised == [nil])
        s.toggle()
        try s.host.press("tray-quit")
        #expect(s.quitPresented == [false])
    }

    @Test func unlockRestoresFullPanel() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        try await s.password()
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.fixture.model.lock.locked }
        await s.fixture.model.unlock(password: "pw")
        try await s.fixture.waitUntil { !s.fixture.model.lock.locked }
        s.toggle()
        #expect(s.host.element("tray-forward-\(Fixture.Showcase.forwards[0])") != nil)
        #expect(!s.host.texts.contains(L("ui-lock-title")))
    }

    @Test func sessionRowFocusesRaisesAndDismisses() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        let id = s.stores.sessions.openLocal()
        s.toggle()
        try s.host.press("tray-session-\(id)")
        #expect(s.focused == [id] && s.raised == [.terminal] && !s.host.isPresented)
    }

    @Test func openMainAndQuitDismiss() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        s.toggle()
        try s.host.press("tray-open")
        #expect(s.raised == [nil] && !s.host.isPresented)
        s.toggle()
        try s.host.press("tray-quit")
        #expect(s.quitPresented == [false] && !s.host.isPresented)
    }

    @Test func lockButtonEnabledOnlyWithPassword() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        s.toggle()
        #expect(!AX.enabled(try #require(s.host.element("tray-lock"))))
        try await s.password()
        try await s.fixture.waitUntil { s.host.element("tray-lock").map(AX.enabled) == true }
        try s.host.press("tray-lock")
        #expect(s.locks == 1 && !s.host.isPresented)
    }

    @Test func trayShowsOnlyItsOwnMcpWriteFailure() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        let enabled = s.stores.ai.servers.mcpEnabled
        s.stores.ai.error = "Unrelated error"
        s.toggle()
        #expect(!s.host.texts.contains("Unrelated error"))
        s.fixture.app.mockFailNext(call: MockCall.saveSettings)
        try s.host.press("tray-mcp")
        try await s.fixture.waitUntil { s.host.element("tray-mcp-error") != nil }
        try s.host.press("tray-mcp")
        try await s.fixture.waitUntil { s.stores.ai.servers.mcpEnabled != enabled && s.host.element("tray-mcp-error") == nil }
    }

    @Test func mcpTogglePreservesPortAndStaysOpen() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        let ai = s.stores.ai
        let initial = ai.servers
        s.toggle()
        try s.host.press("tray-mcp")
        try await s.fixture.waitUntil { ai.servers.mcpEnabled != initial.mcpEnabled }
        #expect(ai.servers.mcpPort == initial.mcpPort && s.host.isPresented)
    }

    @Test func forwardToggleCallsStartOrStopAndStaysOpen() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        let id = Fixture.Showcase.forwards[0]
        let control = "tray-forward-\(id)"
        s.fixture.app.mockPromptNext(prompt: .password)
        s.toggle()
        try s.host.press(control)
        try await s.fixture.waitUntil { !s.stores.prompts.snapshot.pending.isEmpty && s.host.element(control).map(AX.value) == "1" }
        #expect(s.controller.trayStarts == [id] && s.starts == [id])
        try s.host.press(control)
        #expect(s.controller.trayStarts.isEmpty && s.stops == [id])
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.isEmpty && s.host.element(control).map(AX.value) == "0" }
        try s.host.press(control)
        try await s.fixture.waitUntil { s.starts == [id, id] && s.controller.trayStarts.isEmpty && s.host.element(control).map(AX.value) == "1" }
        #expect(s.host.isPresented)
    }

    @Test func actionsRefusedWhileQuitting() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        try await s.password()
        let session = s.stores.sessions.openLocal()
        s.toggle()
        s.busy = true
        let controls = ["tray-session-\(session)", "tray-forward-\(Fixture.Showcase.forwards[0])", "tray-lock", "tray-mcp", "tray-open", "tray-quit"]
        for id in controls {
            try s.host.press(id)
        }
        await Task.yield()
        #expect(s.raised.isEmpty && s.focused.isEmpty && s.starts.isEmpty && s.locks == 0 && s.quitPresented.isEmpty)
        s.toggle()
        s.toggle()
        for id in controls { #expect(s.host.element(id).map(AX.enabled) == false) }
    }

    @Test func liveUpdatesWhileOpen() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        s.toggle()
        let view = try #require(s.host.window.contentView)
        let initialSize = view.intrinsicContentSize
        #expect(initialSize.width == 280)
        let id = Fixture.Showcase.forwards[0]
        let control = "tray-forward-\(id)"
        #expect(s.host.element(control).map(AX.value) == "0")
        try await s.stores.forwards.start(id).get()
        try await s.fixture.waitUntil { s.host.element(control).map(AX.value) == "1" }
        try await s.download()
        func progress() -> String? {
            guard let row = s.stores.tray.snapshot.transfers.first else { return nil }
            return s.host.element("tray-transfer-\(row.id)").map(AX.value)
        }
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .started(total: 100, offset: 20)))
        try await s.fixture.waitUntil { progress() == "20%" }
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .progress(moved: 68, total: 100)))
        try await s.fixture.waitUntil { progress() == "68%" }
        #expect(s.host.element("tray-progress") == nil)
        #expect(!s.host.texts.contains(s.stores.tray.snapshot.transfersSummary))
        #expect(s.host.window.contentView === view && view.intrinsicContentSize.height > initialSize.height)
    }

    @Test func moreRowsCollapseAfterEight() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        let ids = (0..<9).map { _ in s.stores.sessions.openLocal() }
        s.toggle()
        #expect(ids.filter { s.host.element("tray-session-\($0)") != nil }.count == 8)
        let more = try #require(s.host.element("tray-more-sessions"))
        #expect(AX.name(more) == "1 more…")
        AX.press(more)
        #expect(s.raised == [.terminal] && !s.host.isPresented)
    }

    @Test func moreForwardsOpensTheForwardsPage() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        let forwards = s.fixture.app.forwards()
        var input = try #require(forwards.input(id: Fixture.Showcase.forwards[0]))
        input.port = "19876"
        input.name = "Ninth forward"
        let ninth = try await forwards.save(id: nil, input: input)
        s.toggle()
        let ids = Fixture.Showcase.forwards + [ninth]
        #expect(ids.filter { s.host.element("tray-forward-\($0)") != nil }.count == 8)
        try s.host.press("tray-more-forwards")
        #expect(s.raised == [.forwards] && !s.host.isPresented)
    }

    @Test func idleLineWhenNothingRuns() async throws {
        let s = try await TrayScene()
        defer { s.close() }
        s.toggle()
        #expect(s.host.texts.contains("No activity"))
        #expect(s.host.texts.contains("Connected 0"))
        #expect(s.host.element("tray-mcp") != nil)
    }

    @Test func transfersRowOnlyWhenUnfinished() async throws {
        let s = try await TrayScene(.showcase)
        defer { s.close() }
        s.toggle()
        #expect(!s.host.texts.contains(L("ui-nav-transfers")))
        try await s.download()
        try await s.fixture.waitUntil { s.host.texts.contains(L("ui-nav-transfers")) }
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .done))
        try await s.fixture.waitUntil { !s.host.texts.contains(L("ui-nav-transfers")) }
    }

    @Test func languageSwitchRelabelsTheIconWhileIdle() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await TrayScene()
            defer { s.close() }
            s.toggle()
            #expect(s.host.texts.contains("No activity"))
            let calls = s.host.labels.count
            let snapshot = s.stores.tray.snapshot
            try await s.fixture.model.settings.setLanguage(.tag(tag: "zh-Hans"))
            try await s.fixture.waitUntil {
                s.host.labels.count > calls && L("ui-tray-idle") != "No activity" && s.host.texts.contains(L("ui-tray-idle"))
            }
            #expect(s.host.labels.last == "Rokan" && s.stores.tray.snapshot == snapshot)
            try await s.fixture.model.settings.setLanguage(.tag(tag: "en"))
        }
    }
}
