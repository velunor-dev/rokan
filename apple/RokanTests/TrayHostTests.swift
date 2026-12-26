// Press the actual SwiftUI controls through the offscreen host. Keeper keeps the test process
// alive when a scene closes its windows. Quit requests return to the test's reply closure.
// Showcase memory changes on every monitor tick. The hidden probe test uses it to identify readings and
// NSImage identity to count redraws, advancing its clock at the slowest item's last in-window reading. It
// shortens the mock tick to 100 ms so its 60 ticks take 6 s rather than a minute; the probe's injected clock
// still spans the same 60-second window.
@testable import Rokan
import AppKit
import os
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor private final class Scene {
    let fixture: Fixture
    let stores: Stores
    let host: TestStatusHost
    var pinItems: [TestStatusHost] = []
    let delegate = AppDelegate()
    var window: NSWindow { delegate.windowController!.window! }
    var replies: [Bool] = []
    var quitResults: [NSApplication.TerminateReply] = []

    init(prepare: (Fixture) -> Void = { _ in }) async throws {
        _ = Keeper.window
        (fixture, stores) = try await Fixture.stores(.showcase, prepare: prepare)
        host = TestStatusHost()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false }, pasteboard: NSPasteboard.Name(UUID().uuidString),
                         downloads: FileManager.default.temporaryDirectory.path, quit: { [weak self] in
            guard let self else { return }
            #expect(!host.isPresented)
            quitResults.append(delegate.terminate { [weak self] in self?.replies.append($0) })
        }, status: host, pinHosts: { [unowned self] in
            let item = TestStatusHost()
            pinItems.append(item)
            return item
        })
    }

    func close() {
        for item in pinItems.reversed() { item.close() }
        host.close()
        window.close()
        fixture.model.shutdown()
    }

    func hide() {
        _ = stores.sessions.openLocal()
        fixture.model.page = .settings
        window.performClose(nil)
        #expect(delegate.mainWindowHidden && !window.isVisible)
    }

    func holdTrayPrompt() async throws -> PromptPresenter {
        hide()
        let presenter = try #require(delegate.promptPresenter)
        presenter.held = true
        try await startPromptingForward()
        try await fixture.waitUntil { !self.stores.prompts.snapshot.pending.isEmpty }
        return presenter
    }

    func startPromptingForward() async throws {
        let id = Fixture.Showcase.forwards[0]
        try await fixture.waitUntil { self.stores.tray.snapshot.forwards.contains { $0.id == id } }
        fixture.app.mockPromptNext(prompt: .password)
        host.clicked?()
        try host.press("tray-forward-\(id)")
    }
}

@MainActor @Suite(.serialized) struct TrayHostTests {
    @Test func onlyTheDispatchedStatusButtonDownExemptsResignKey() throws {
        let app = try #require(NSApp as? RokanApplication)
        let window = Keeper.window
        let button = NSButton(frame: NSRect(x: 0, y: 0, width: 24, height: 24))
        window.contentView?.addSubview(button)
        defer { button.removeFromSuperview(); app.openPanelButton = nil }

        let seen = Box<[Bool]>([])
        let monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .leftMouseUp]) { _ in
            seen.value.append(app.dispatchingStatusButtonDown)
            return nil
        }
        defer { if let monitor { NSEvent.removeMonitor(monitor) } }

        func send(_ type: NSEvent.EventType, x: CGFloat = 12) throws {
            let event = try #require(NSEvent.mouseEvent(with: type, location: NSPoint(x: x, y: 12), modifierFlags: [],
                                                        timestamp: 0, windowNumber: window.windowNumber, context: nil,
                                                        eventNumber: 1, clickCount: 1, pressure: 1))
            app.sendEvent(event)
            #expect(!app.dispatchingStatusButtonDown)
        }
        try send(.leftMouseDown)
        app.openPanelButton = button
        try send(.leftMouseDown)
        try send(.rightMouseDown)
        try send(.leftMouseUp)
        try send(.leftMouseDown, x: 40)
        let cover = NSView(frame: button.frame)
        window.contentView?.addSubview(cover, positioned: .above, relativeTo: button)
        defer { cover.removeFromSuperview() }
        try send(.leftMouseDown)
        #expect(seen.value == [false, true, true, false, false, false])
    }

    @Test func stopDuringSheetCreationKeepsWindowHidden() async throws {
        let s = try await Scene()
        defer { s.close() }
        let presenter = try await s.holdTrayPrompt()
        let makeSheet = presenter.makeSheet
        let forwards = s.fixture.app.forwards()
        let prompts = s.fixture.app.prompts()
        var creations = 0
        presenter.makeSheet = { content in
            let sheet = makeSheet(content)
            creations += 1
            let stopped = DispatchSemaphore(value: 0)
            Task.detached(priority: .userInitiated) {
                await forwards.stop(id: Fixture.Showcase.forwards[0])
                let deadline = ContinuousClock.now + .seconds(2)
                while !prompts.state().pending.isEmpty && ContinuousClock.now < deadline {
                    try? await Task.sleep(for: .milliseconds(1))
                }
                stopped.signal()
            }
            stopped.wait()
            #expect(prompts.state().pending.isEmpty)
            return sheet
        }
        var raises = 0
        s.delegate.activate = { raises += 1 }
        presenter.held = false
        #expect(creations == 1 && raises == 0)
        #expect(presenter.sheet == nil && s.window.attachedSheet == nil)
        #expect(s.delegate.mainWindowHidden && !s.window.isVisible && s.host.isPresented)
        #expect(s.stores.prompts.snapshot.pending.isEmpty)
    }

    @Test(arguments: [false, true]) func changedFrontIsRenderedBeforeSheetAttachment(duringRaise: Bool) async throws {
        let s = try await Scene()
        defer { s.close() }
        s.hide()
        let presenter = try #require(s.delegate.promptPresenter)
        presenter.held = true
        s.fixture.app.mockPromptNext(prompt: .password)
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[4])
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.count == 1 }
        s.fixture.app.mockPromptNext(prompt: .hostKey)
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[8])
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.count == 2 }
        let first = s.stores.prompts.snapshot.pending[0].id
        let second = s.stores.prompts.snapshot.pending[1].id
        let prompts = s.fixture.app.prompts()
        func withdrawFirst() {
            do { try prompts.answerPassword(id: first, password: nil) }
            catch { Issue.record(error) }
        }

        let makeSheet = presenter.makeSheet
        var created = 0
        presenter.makeSheet = { content in
            let sheet = makeSheet(content)
            created += 1
            if created == 1 && !duringRaise { withdrawFirst() }
            return sheet
        }
        s.delegate.activate = {
            if duringRaise { withdrawFirst() }
            else { #expect(s.stores.prompts.snapshot.pending.first?.id == second) }
        }
        defer { s.delegate.activate = { NSApp.activate() } }
        presenter.held = false
        let sheet = try #require(s.window.attachedSheet)
        #expect(s.stores.prompts.snapshot.pending.first?.id == second)
        sheet.contentView?.layoutSubtreeIfNeeded()
        #expect(AX.find("prompt-trust", in: sheet) != nil)
        #expect(AX.find("prompt-password", in: sheet) == nil)
    }

    @Test func withdrawalAsTrayDismissesDoesNotRaiseWindow() async throws {
        final class TraySubview: NSView {
            var removed: (() -> Void)?
            override func viewWillMove(toWindow window: NSWindow?) {
                if window == nil { removed?() }
                super.viewWillMove(toWindow: window)
            }
        }

        let s = try await Scene()
        defer { s.close() }
        let presenter = try await s.holdTrayPrompt()
        let view = TraySubview()
        let prompts = s.fixture.app.prompts()
        try #require(s.host.window.contentView).addSubview(view)
        view.removed = { prompts.cancelAll() }
        presenter.held = false
        #expect(prompts.state().pending.isEmpty && !s.host.isPresented)
        #expect(s.delegate.mainWindowHidden && !s.window.isVisible)
        #expect(presenter.sheet == nil && s.window.attachedSheet == nil)
    }

    @Test func withdrawalDuringRaiseDoesNotAttachSheet() async throws {
        let s = try await Scene()
        defer { s.close() }
        let presenter = try await s.holdTrayPrompt()
        let prompts = s.fixture.app.prompts()
        s.delegate.activate = { prompts.cancelAll() }
        presenter.held = false
        #expect(presenter.sheet == nil && s.window.attachedSheet == nil)
        #expect(s.stores.prompts.snapshot.pending.isEmpty)
    }

    @Test(arguments: [false, true]) func pinnedIdleMeasuresOnlyTheHiddenWindow(reveal: Bool) async throws {
        let s = try await Scene { $0.app.mockTick(millis: 100) }
        defer { s.close() }
        let probe = Probe(mode: .pinnedIdle, model: s.fixture.model, delegate: s.delegate, app: s.fixture.app, stores: s.stores)
        var events: [String] = []
        let close = s.window.publisher(for: \.isVisible).filter { !$0 }.sink { _ in
            events.append("close")
            let snapshot = s.stores.pins.snapshot
            #expect(snapshot.style == .bars && snapshot.showNames)
            #expect(snapshot.rows.count == 4)
            #expect(snapshot.rows.allSatisfy { $0.state == .live && s.stores.monitor.usage[$0.connection]?.cpu != nil })
            #expect(s.stores.tray.snapshot.busy)
        }
        defer { close.cancel() }
        var expectedUpdates = 0, expectedRedraws = 0
        let clock = OSAllocatedUnfairLock(initialState: 100.0)
        try await probe.run(firstFrame: 0, now: { clock.withLock { $0 } }, sleep: { duration in
            events.append("sample")
            close.cancel()
            #expect(duration == .seconds(60))
            #expect(s.delegate.mainWindowHidden && !s.window.isVisible)
            let items = s.pinItems.filter { !$0.removed }
            #expect(items.count == 4)
            #expect(items.allSatisfy { $0.image != nil && $0.title != nil })
            guard let controller = s.delegate.pinnedController, let report = controller.onReading else {
                Issue.record("Missing pinned reading observer")
                return
            }
            let ticks = reveal ? 5 : 60
            var memory = s.stores.monitor.usage.compactMapValues(\.memory)
            let hosts = Dictionary(uniqueKeysWithValues: items.map { (ObjectIdentifier($0), $0) })
            var images = hosts.compactMapValues(\.image)
            var updates = hosts.mapValues { _ in 0 }, redraws = updates
            var late = Set<ObjectIdentifier>()
            clock.withLock { $0 = 160 }
            controller.onReading = { id, usage in
                report(id, usage)
                guard let host = hosts[id] else { return }
                if let image = host.image, images[id] !== image {
                    images[id] = image
                    _ = image.tiffRepresentation
                    redraws[id, default: 0] += 1
                }
                guard let value = usage.memory, value != memory[usage.connection] else { return }
                memory[usage.connection] = value
                if expectedUpdates == ticks {
                    late.insert(id)
                } else {
                    updates[id, default: 0] += 1
                    if updates.values.min() == ticks {
                        expectedUpdates = ticks
                        expectedRedraws = redraws.values.min() ?? 0
                        clock.withLock { $0 = 160.001 }
                    }
                }
            }
            do {
                try await s.fixture.waitUntil(seconds: 2 * ticks + 15) { late.count == 4 }
            } catch { Issue.record("Showcase readings per item: \(updates.values.sorted()), late items: \(late.count)") }
            #expect(expectedUpdates == ticks && expectedRedraws < ticks)
            if !reveal { #expect(expectedRedraws > 0) }
            if reveal {
                s.window.orderFront(nil)
                #expect(s.window.isVisible)
                s.window.orderOut(nil)
            }
            clock.withLock { $0 = 161.000 }
        }, emit: { line in
            #expect(s.stores.pins.snapshot.rows.isEmpty && !s.stores.tray.snapshot.busy)
            #expect(s.pinItems.allSatisfy { $0.removed })
            let fields = line.split(separator: " ")
            #expect(fields.count == 7 && fields.prefix(2) == ["PERF", "pinned-idle"])
            let cpu = fields.dropFirst(2).first ?? ""
            #expect(cpu.hasPrefix("cpu=") && Double(cpu.dropFirst(4)) != nil)
            #expect(fields.dropFirst(3).first == "items=4")
            #expect(fields.dropFirst(4).first == "updates=\(expectedUpdates)")
            #expect(fields.dropFirst(5).first == "redraws=\(expectedRedraws)")
            #expect(fields.last == (reveal ? "hidden=0" : "hidden=1"))
            events.append("output")
        }, terminate: {
            #expect(s.delegate.terminate { _ in Issue.record("unexpected quit reply") } == .terminateNow)
            #expect(s.window.attachedSheet == nil)
            events.append("terminate")
        })
        #expect(events == ["close", "sample", "output", "terminate"])
    }

    @Test func pinnedIdleRejectsLateCPUSampleAfterUnpinning() async throws {
        let s = try await Scene()
        defer { s.close() }
        let probe = Probe(mode: .pinnedIdle, model: s.fixture.model, delegate: s.delegate, app: s.fixture.app, stores: s.stores)
        let clock = OSAllocatedUnfairLock(initialState: 100.0)
        await #expect(throws: PinnedSampleTimingError.self) {
            try await probe.run(firstFrame: 0, now: { clock.withLock { $0 } }, sleep: { _ in
                clock.withLock { $0 = 161.001 }
            }, emit: { _ in Issue.record("Unexpected PERF output for a late sample") }, terminate: {})
        }
        #expect(s.stores.pins.snapshot.rows.isEmpty && !s.stores.tray.snapshot.busy)
        #expect(s.pinItems.allSatisfy { $0.removed })
    }

    @Test func pinnedIdleLaunchSelectsOnlyPerfShowcasePins() throws {
        let args = ["-RokanMock", "showcase", "-RokanPerf", "pinned-idle"]
        let selected = try Launch.parse(args, environment: [:])
        guard case .mock(.showcase, let mode?, _) = selected else {
            Issue.record("expected the pinned-idle probe")
            return
        }
        #expect(mode == .pinnedIdle)
        let make = { Issue.record("factory must be lazy"); return TestStatusHost() as any StatusHost }
        #if ROKAN_PERF
        #expect(AppDelegate.pinHosts(for: selected, make: make) != nil)
        #else
        #expect(AppDelegate.pinHosts(for: selected, make: make) == nil)
        #endif
        for other in [
            try Launch.parse(args + ["-RokanSmoke", "1"], environment: [:]),
            try Launch.parse(args, environment: ["XCTestConfigurationFilePath": "test"]),
            try Launch.parse(["-RokanMock", "showcase", "-RokanPerf", "overview-idle"], environment: [:])
        ] {
            #expect(AppDelegate.pinHosts(for: other, make: make) == nil)
        }
        #expect(throws: Launch.Invalid.self) { try Launch.parse(["-RokanPerf", "pinned-idle"], environment: [:]) }
        #expect(throws: Launch.Invalid.self) { try Launch.parse(["-RokanMock", "large", "-RokanPerf", "pinned-idle"], environment: [:]) }
        for conflict in [["-RokanIsolated", "/tmp"], ["-RokanMockPrompt", "password"], ["-RokanPerf", "idle"], ["-RokanMock", "large"]] {
            #expect(throws: Launch.Invalid.self) { try Launch.parse(args + conflict, environment: [:]) }
        }
    }

    @Test func normalHostCreatesPinsAndPlainDiagnosticLaunchesSkipThem() throws {
        _ = Keeper.window
        let host = TestStatusHost()
        defer { host.close() }
        var calls = 0
        let make = { calls += 1; return host as any StatusHost }
        let smoke = try Launch.parse(["Rokan", "-RokanMock", "showcase", "-RokanSmoke", "1"], environment: [:])
        for launch in [Launch.test, .mock(.showcase, probe: nil, prompt: nil), smoke, .isolated(FileManager.default.temporaryDirectory)] {
            #expect(AppDelegate.pinHosts(for: launch, make: make) == nil)
        }
        let factory = try #require(AppDelegate.pinHosts(for: .host, make: make))
        #expect(calls == 0)
        #expect(factory() === host && calls == 1)
    }

    @Test func exemptionClearedOnlyByItsOwnButton() throws {
        let app = try #require(NSApp as? RokanApplication)
        let a = NSButton(), b = NSButton()
        defer { app.openPanelButton = nil }
        app.openPanelButton = a
        app.clearExemption(for: a)
        #expect(app.openPanelButton == nil)
        app.openPanelButton = b
        app.clearExemption(for: a)
        #expect(app.openPanelButton === b)
        app.clearExemption(for: b)
        #expect(app.openPanelButton == nil)
    }

    @Test func lateResignKeepsReplacementPanelAndButtonExemption() throws {
        let app = try #require(NSApp as? RokanApplication)
        let button = NSButton(frame: NSRect(x: 10, y: 32, width: 24, height: 24))
        Keeper.window.contentView?.addSubview(button)
        let host = StatusItem(item: nil, button: button)
        defer {
            host.remove()
            button.removeFromSuperview()
        }
        let first = NSTextField(labelWithString: "First")
        host.present(first)
        let oldPanel = try #require(first.window)
        host.dismiss()
        let second = NSTextField(labelWithString: "Second")
        host.present(second)
        let current = try #require(second.window)
        try #require(current !== oldPanel)

        host.windowDidResignKey(Notification(name: NSWindow.didResignKeyNotification, object: oldPanel))
        #expect(host.isPresented && current.isVisible)
        #expect(app.openPanelButton === button)
        host.windowDidResignKey(Notification(name: NSWindow.didResignKeyNotification, object: current))
        #expect(!host.isPresented && app.openPanelButton == nil)
    }

    @Test func pinMonitorReleasedOnPresentationFailureAndWindowDismissal() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        try await stores.pins.pin(id).get()
        let window = Keeper.window
        let button = NSButton(frame: NSRect(x: 8, y: 8, width: 24, height: 24))
        let host = StatusItem(item: nil, button: button)
        defer { host.remove(); button.removeFromSuperview() }
        let controller = PinnedController(model: fixture.model, stores: stores, actions: PinnedActions(
            raise: { _ in }, focus: { _ in }, connect: { _ in "" }, showFiles: {}
        )) { host }
        defer { withExtendedLifetime(controller) {} }
        host.clicked?()
        #expect(!host.isPresented && stores.pinnedMonitor.connection == nil)
        window.contentView?.addSubview(button)
        var retiredPanel: NSWindow?
        for close in ["escape", "outside", "resign"] {
            host.clicked?()
            let panel = try #require(NSApp.windows.first { $0.delegate === host })
            retiredPanel?.cancelOperation(nil)
            try #require(host.isPresented && stores.pinnedMonitor.connection == id)
            switch close {
            case "escape": panel.cancelOperation(nil)
            case "outside":
                let event = try #require(NSEvent.mouseEvent(with: .otherMouseDown, location: NSPoint(x: 45, y: 12),
                                                            modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber,
                                                            context: nil, eventNumber: 1, clickCount: 1, pressure: 1))
                NSApp.sendEvent(event)
            default: host.windowDidResignKey(Notification(name: NSWindow.didResignKeyNotification, object: panel))
            }
            #expect(!host.isPresented && stores.pinnedMonitor.connection == nil)
            retiredPanel = panel
        }
    }

    @Test(arguments: [true, false]) func onlyClosingTheWindowEndsTheBatch(running: Bool) async throws {
        let s = try await Scene()
        defer { s.close() }
        let batch = try #require(s.delegate.windowController).state.batch
        batch.active = true
        batch.checked = [Fixture.Showcase.hosts[0]]
        batch.command = "uptime"
        if running { _ = s.stores.sessions.openLocal() }
        s.window.performClose(nil)
        #expect(!s.window.isVisible && s.delegate.mainWindowHidden == running)
        #expect(batch.active == running && batch.checked.isEmpty != running && batch.command == (running ? "uptime" : ""))
    }

    enum LockReopen: CaseIterable { case pin, tray }

    @Test(arguments: LockReopen.allCases)
    func unseenLockReplacesTerminalBeforeWindowIsRaised(_ route: LockReopen) async throws {
        let s = try await Scene()
        defer { s.close() }
        let model = s.fixture.model
        try await model.setPassword(current: nil, newPassword: "pw")
        let connection = Fixture.Showcase.hosts[0]
        try await s.stores.pins.pin(connection).get()
        let session = s.stores.sessions.connect(connection: connection)
        let tab = try #require(s.stores.sessions.activeTab?.id)
        model.page = .terminal
        try await s.fixture.waitUntil {
            s.pinItems.count == 1 && AX.find("tab-\(tab)", in: s.window) != nil && AX.find("terminal-\(session)", in: s.window) != nil
        }
        s.window.performClose(nil)
        try #require(!s.window.isVisible && s.delegate.mainWindowHidden)
        let front = s.delegate.makeKeyAndOrderFront
        defer { s.delegate.makeKeyAndOrderFront = front }
        var raises = 0
        s.delegate.makeKeyAndOrderFront = { window in
            raises += 1
            #expect(model.screen == .locked)
            front(window)
            let identifiers = AX.all(in: window).compactMap(AX.identifier)
            #expect(identifiers.contains("lock-password"))
            #expect(!identifiers.contains("tab-\(tab)"))
            #expect(!identifiers.contains("terminal-\(session)"))
        }
        s.fixture.lockUnseen()
        try #require(model.lockedNow && model.screen == .shell)
        switch route {
        case .pin: s.pinItems[0].clicked?()
        case .tray:
            s.host.clicked?()
            try s.host.press("tray-open")
        }
        #expect(raises == 1 && s.window.isVisible)
    }

    @Test func pinnedIconOpensPanelAndTerminal() async throws {
        let s = try await Scene()
        defer { s.close() }
        let connection = Fixture.Showcase.hosts[0]
        try await s.stores.pins.pin(connection).get()
        try await s.fixture.waitUntil { s.pinItems.count == 1 }
        s.hide()
        let pin = try #require(s.pinItems.first)
        pin.clicked?()
        try pin.press("pin-terminal")
        try await s.fixture.waitUntil { s.window.isVisible && s.fixture.model.page == .terminal }
        #expect(!s.delegate.mainWindowHidden && !pin.isPresented)
        guard case .ssh(let id, _) = s.stores.sessions.focusedSession?.target else {
            Issue.record("Expected the pinned server's terminal")
            return
        }
        #expect(id == connection)
    }

    @Test func openingEitherItemDismissesTheOther() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.fixture.app.pins().pin(connection: Fixture.Showcase.hosts[0])
        try await s.fixture.waitUntil { s.pinItems.count == 1 }
        let pin = try #require(s.pinItems.first)
        pin.clicked?()
        #expect(pin.isPresented && !s.host.isPresented)
        s.host.clicked?()
        #expect(s.host.isPresented && !pin.isPresented && s.stores.pinnedMonitor.connection == nil)
        pin.clicked?()
        #expect(pin.isPresented && !s.host.isPresented && s.stores.pinnedMonitor.connection == Fixture.Showcase.hosts[0])
    }

    @Test func transientAppearanceDoesNotNotifyButLastingChangeDoes() async {
        func nextMainQueueTurn() async {
            await withCheckedContinuation { continuation in
                DispatchQueue.main.async { continuation.resume() }
            }
        }

        let button = NSButton()
        Keeper.window.contentView?.addSubview(button)
        button.appearance = NSAppearance(named: .darkAqua)
        let host = StatusItem(item: nil, button: button)
        defer {
            host.remove()
            button.removeFromSuperview()
        }
        var notifications = 0
        host.onAppearanceChange = { notifications += 1 }

        button.appearance = NSAppearance(named: .vibrantDark)
        #expect(button.effectiveAppearance.name == .vibrantDark)
        button.appearance = NSAppearance(named: .darkAqua)
        #expect(button.effectiveAppearance.name == .darkAqua)
        await nextMainQueueTurn()
        #expect(notifications == 0)

        button.appearance = NSAppearance(named: .aqua)
        await nextMainQueueTurn()
        #expect(notifications == 1)
        await nextMainQueueTurn()
        #expect(notifications == 1)

        button.appearance = NSAppearance(named: .darkAqua)
        await nextMainQueueTurn()
        #expect(notifications == 2)
    }

    @Test func showSkipsUnchangedValues() {
        final class CountingButton: NSButton {
            var imageWrites = 0
            var titleWrites = 0
            var positionWrites = 0

            override var image: NSImage? { didSet { imageWrites += 1 } }
            override var title: String { didSet { titleWrites += 1 } }
            override var imagePosition: NSControl.ImagePosition { didSet { positionWrites += 1 } }
        }

        let button = CountingButton()
        let host = StatusItem(item: nil, button: button)
        defer { host.remove() }
        let image = NSImage(size: NSSize(width: 16, height: 16))
        host.show(image: image, label: "CPU 10%", title: "Server", toolTip: "Server", length: 80)
        let imageWrites = button.imageWrites
        let titleWrites = button.titleWrites
        let positionWrites = button.positionWrites

        host.show(image: image, label: "CPU 11%", title: "Server", toolTip: "Server", length: 80)
        #expect(button.imageWrites == imageWrites)
        #expect(button.titleWrites == titleWrites)
        #expect(button.positionWrites == positionWrites)
        #expect(button.accessibilityLabel() == "CPU 11%")

        let replacement = NSImage(size: image.size)
        host.show(image: replacement, label: "CPU 11%", title: "Server", toolTip: "Server", length: 80)
        #expect(button.imageWrites == imageWrites + 1)
    }

    @Test func removedItemIgnoresClicks() {
        _ = Keeper.window
        let button = NSButton()
        let host = StatusItem(item: nil, button: button)
        var clicks = 0
        host.clicked = { clicks += 1 }
        button.performClick(nil)
        #expect(clicks == 1)
        host.remove()
        #expect(host.clicked == nil && button.target == nil && button.action == nil)
        button.performClick(nil)
        #expect(clicks == 1)
    }

    @Test func sessionClickRaisesHiddenWindowOnTerminal() async throws {
        let s = try await Scene()
        defer { s.close() }
        let id = s.stores.sessions.openLocal()
        s.hide()
        #expect(s.stores.sessions.focusedSession?.id != id)
        s.host.clicked?()
        try s.host.press("tray-session-\(id)")
        #expect(s.window.isVisible && !s.delegate.mainWindowHidden && !s.host.isPresented)
        #expect(s.fixture.model.page == .terminal && s.stores.sessions.focusedSession?.id == id)
    }

    @Test func trayForwardThatPromptsRaisesForwardsPage() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.hide()
        var raises = 0
        s.delegate.makeKeyAndOrderFront = { window in
            raises += 1
            #expect(!s.host.isPresented && window.attachedSheet == nil)
            window.makeKeyAndOrderFront(nil)
        }
        defer { s.delegate.makeKeyAndOrderFront = { $0.makeKeyAndOrderFront(nil) } }
        try await s.startPromptingForward()
        try await s.fixture.waitUntil { s.delegate.promptPresenter?.sheet?.isVisible == true }
        let sheet = try #require(s.window.attachedSheet)
        #expect(s.window.isVisible && !s.delegate.mainWindowHidden && !s.host.isPresented)
        #expect(raises == 1 && s.fixture.model.page == .forwards && sheet === s.delegate.promptPresenter?.sheet)
        let field = try #require(AX.find("prompt-password", in: sheet))
        field.setValue("test-password", forKey: "accessibilityValue")
        AX.press(try #require(AX.find("prompt-submit", in: sheet)))
        try await s.fixture.waitUntil {
            s.window.attachedSheet == nil && s.stores.forwards.snapshot.rows.first { $0.id == Fixture.Showcase.forwards[0] }?.state == .running
        }
    }

    @Test func stoppingATrayStartWithdrawsThePromptWithoutRaising() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.hide()
        let presenter = try #require(s.delegate.promptPresenter)
        presenter.held = true
        var raises = 0
        s.delegate.activate = { raises += 1 }
        try await s.startPromptingForward()
        let control = "tray-forward-\(Fixture.Showcase.forwards[0])"
        try await s.fixture.waitUntil { !s.stores.prompts.snapshot.pending.isEmpty && s.host.element(control).map(AX.value) == "1" }
        try s.host.press(control)
        try await s.fixture.waitUntil { s.stores.prompts.snapshot.pending.isEmpty && s.host.element(control).map(AX.value) == "0" }
        presenter.held = false
        #expect(raises == 0 && presenter.sheet == nil && !s.window.isVisible)
        #expect(s.fixture.model.page == .settings && s.host.isPresented)
    }

    @Test func lockWithUnobservedPromptWithdrawalKeepsWindowHidden() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        let presenter = try await s.holdTrayPrompt()
        s.fixture.lockUnseen()
        #expect(!s.stores.prompts.snapshot.pending.isEmpty && s.fixture.app.prompts().state().pending.isEmpty)
        presenter.held = false
        #expect(presenter.sheet == nil && s.delegate.mainWindowHidden && !s.window.isVisible)
    }

    @Test func sessionPromptRestoresMiniaturizedWindowOnCurrentPage() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.fixture.model.page = .settings
        var raises = 0
        s.delegate.activate = { raises += 1 }
        s.window.miniaturize(nil)
        try await s.fixture.waitUntil { s.window.isMiniaturized }
        s.fixture.app.mockPromptNext(prompt: .password)
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[4])
        try await s.fixture.waitUntil { s.delegate.promptPresenter?.sheet != nil }
        #expect(raises == 1 && !s.window.isMiniaturized && s.window.isVisible)
        #expect(s.fixture.model.page == .settings)
    }

    @Test func quitFromTrayAsksOnceWhileBusy() async throws {
        let s = try await Scene()
        defer { s.close() }
        s.hide()
        s.host.clicked?()
        try s.host.press("tray-quit")
        #expect(s.quitResults == [.terminateLater])
        try await s.fixture.waitUntil { s.window.attachedSheet != nil }
        let sheet = try #require(s.window.attachedSheet)
        #expect(s.window.isVisible && !s.host.isPresented)
        s.host.clicked?()
        let quit = try #require(s.host.element("tray-quit"))
        #expect(!AX.enabled(quit))
        AX.press(quit)
        #expect(s.quitResults == [.terminateLater] && s.replies.isEmpty)
        #expect(s.window.attachedSheet === sheet && sheet.attachedSheet == nil)
        try await s.fixture.waitUntil { AX.find("quit-busy-cancel", in: sheet) != nil }
        AX.press(try #require(AX.find("quit-busy-cancel", in: sheet)))
        try await s.fixture.waitUntil { s.replies == [false] && s.window.attachedSheet == nil }
        #expect(s.window.isVisible && s.fixture.app.tray().state().busy)
    }

    @Test func lockClosesPanelAndShowsLockedIcon() async throws {
        let s = try await Scene()
        defer { s.close() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        try await s.fixture.waitUntil { s.fixture.model.lock.password }
        s.host.clicked?()
        try s.host.press("tray-lock")
        try await s.fixture.waitUntil { s.fixture.model.lockedNow && s.host.image === TrayIconImage.image(for: .locked) }
        #expect(!s.host.isPresented && s.host.labels.last == L("ui-tray-label-locked"))
    }

    @Test func panelFrameStaysOnScreen() {
        let screen = NSRect(x: 0, y: 40, width: 1200, height: 760)
        func frame(_ x: CGFloat, _ height: CGFloat, on screen: NSRect) -> NSRect {
            panelFrame(anchor: NSRect(x: x, y: screen.maxY, width: 24, height: 24), screen: screen, content: NSSize(width: 280, height: height))
        }
        #expect(frame(400, 230, on: screen) == NSRect(x: 400, y: 562, width: 280, height: 230))
        #expect(frame(1190, 300, on: screen) == NSRect(x: 912, y: 492, width: 280, height: 300))
        #expect(frame(0, 2000, on: screen) == NSRect(x: 8, y: 48, width: 280, height: 744))
        let secondary = NSRect(x: -900, y: -200, width: 900, height: 300)
        #expect(frame(-20, 340, on: secondary) == NSRect(x: -288, y: -192, width: 280, height: 284))
    }
}
