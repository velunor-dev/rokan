// Hosted tests of window lifetime, geometry, menu routing and system events.
// Keeper prevents AppKit from terminating the host when a test closes or hides its last window.
// Disable autosave or use disposable names to leave the user's frame alone. Refresh management data explicitly
// if occlusion can suspend page refreshes. Use private notifications and a recording activity holder.
// Exercise a busy close before prompt attachment because a document-modal sheet disables the parent's button.
@testable import Rokan
import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor private final class SystemCalls {
    var begun = 0
    var ended = 0
    var woke = 0

    var holder: ActivityHolder {
        ActivityHolder(
            begin: { self.begun += 1; return NSObject() },
            end: { _ in self.ended += 1 }
        )
    }
}

@MainActor enum Keeper {
    static let window: NSWindow = {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 80, height: 60), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.orderBack(nil)
        return window
    }()
}

@MainActor @Suite(.serialized) struct WindowTests {
    private func present(_ scenario: MockScenario) async throws -> (Fixture, AppDelegate) {
        let fixture = try await Fixture.make(scenario)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge), saveFrame: false, reduceMotion: { false })
        return (fixture, delegate)
    }

    private func close(_ fixture: Fixture, _ delegate: AppDelegate) {
        withExtendedLifetime(delegate) { fixture.model.shutdown() }
    }

    private func press(_ characters: String, _ modifiers: NSEvent.ModifierFlags, keyCode: UInt16) -> Bool {
        let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: modifiers, timestamp: 0, windowNumber: 0, context: nil,
            characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: keyCode
        )!
        return NSApp.mainMenu!.performKeyEquivalent(with: event)
    }

    private func viewMenu() -> NSMenu {
        NSApp.mainMenu!.items[2].submenu!
    }

    @Test func closeTearsDownSheets() async throws {
        _ = Keeper.window
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
        let controller = try #require(delegate.windowController)
        let window = try #require(controller.window)
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        try await stores.editor.open(id: Fixture.Showcase.hosts[9], group: nil).get()
        controller.state.sheet = .editor
        try await fixture.waitUntil { window.attachedSheet != nil }
        window.close()
        #expect(!window.isVisible)
        #expect(controller.state.sheet == nil)
        #expect(!stores.editor.snapshot.open)
        withExtendedLifetime(delegate) {}
    }

    private func windowScene() async throws -> (Fixture, Stores, AppDelegate, NSWindow) {
        _ = Keeper.window
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
        return (fixture, stores, delegate, try #require(delegate.windowController?.window))
    }

    @Test func aboutLicenseOpensAsText() async throws {
        let (fixture, _, delegate, window) = try await windowScene()
        AX.enable(true)
        defer {
            window.endSheets()
            window.close()
            AX.enable(false)
            close(fixture, delegate)
        }
        delegate.windowController?.state.settingsCategory = .about
        fixture.model.page = .settings
        try await fixture.waitUntil { AX.find("about-license", in: window) != nil }
        let button = try #require(AX.find("about-license", in: window))
        var document: NSTextView?
        AX.press(button)
        try await fixture.waitUntil {
            guard let sheet = window.attachedSheet, sheet.isVisible else { return false }
            document = sheet.shown(NSTextView.self).first { !$0.isFieldEditor && !$0.visibleRect.isEmpty }
            return document != nil
        }

        let file = try #require(Bundle.main.url(forResource: "LICENSE", withExtension: nil))
        let length = try String(contentsOf: file, encoding: .utf8).count
        let text = try #require(document)
        #expect(text.string.count == length)
        #expect(AX.value(text).count == length)
        #expect(text.bounds.height > text.visibleRect.height)
        #expect(!text.isEditable && text.isSelectable)
    }

    @Test func theNotificationsPopoverStaysClosedAcrossALock() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        AX.enable(true)
        defer {
            window.close()
            AX.enable(false)
            withExtendedLifetime(delegate) { fixture.model.shutdown() }
        }
        let state = try #require(delegate.windowController?.state)
        let unread = { fixture.app.activity().state().unreadAlerts }
        let bell = { AX.find("topbar-notifications", in: window) }
        let alert = {
            fixture.app.mockFailNext(call: MockCall.openSshTerminal)
            let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
            try await fixture.waitUntil { stores.activity.snapshot.entries.contains { $0.session == session && $0.alert } }
        }
        fixture.model.page = .overview
        try await fixture.waitUntil { state.liveDocks["overview"]?.contains(.bottom) == true }
        await state.toggleDock(.bottom, page: .overview, settings: fixture.model.settings)
        try await alert()
        try await fixture.waitUntil { unread() == 1 }
        window.orderFrontRegardless()
        try await fixture.waitUntil { bell() != nil }
        AX.press(try #require(bell()))
        try await fixture.waitUntil { unread() == 0 && bell().map(AX.selected) == true }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        await fixture.model.lockApp()
        try await fixture.waitUntil { fixture.model.lock.locked }
        #expect(!state.notifications)
        await fixture.model.unlock(password: "pw")
        try await fixture.waitUntil { !fixture.model.lock.locked && bell() != nil }
        try await alert()
        try await Task.sleep(for: .milliseconds(100))
        #expect(!state.notifications)
        #expect(unread() == 1)
        #expect(bell().map(AX.selected) == false)
    }

    @Test func authPromptDisablesTheMainCloseButton() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        fixture.app.mockPromptNext(prompt: .password)
        stores.sessions.connect(connection: Fixture.Showcase.hosts[4])
        let presenter = try #require(delegate.promptPresenter)
        try await fixture.waitUntil { presenter.sheet?.sheetParent === window }
        let button = try #require(window.standardWindowButton(.closeButton))
        let sheet = try #require(presenter.sheet)
        #expect(!button.isEnabled)
        button.performClick(nil)
        #expect(window.isVisible && !delegate.mainWindowHidden)
        #expect(window.attachedSheet === sheet && !stores.prompts.snapshot.pending.isEmpty)
    }

    @Test func vaultResetConfirmationKeepsNativeCloseBehavior() async throws {
        _ = Keeper.window
        let (fixture, delegate) = try await present(.rootMissing)
        let window = try #require(delegate.windowController?.window)
        AX.enable(true)
        defer { AX.enable(false); window.close(); fixture.model.shutdown() }
        window.orderFrontRegardless()
        try await fixture.waitUntil { AX.find("boot-reset", in: window) != nil }
        AX.press(try #require(AX.find("boot-reset", in: window)))
        try await fixture.waitUntil { window.attachedSheet != nil }
        #expect(fixture.model.pending == .reset)
        let sheet = try #require(window.attachedSheet)
        defer { if sheet.sheetParent === window { window.endSheet(sheet, returnCode: .alertSecondButtonReturn) } }
        let button = try #require(window.standardWindowButton(.closeButton))
        #expect(!button.isEnabled)
        button.performClick(nil)
        #expect(window.isVisible && window.attachedSheet === sheet && fixture.model.pending == .reset)
        window.performClose(nil)
        #expect(window.isVisible && window.attachedSheet === sheet && fixture.model.pending == .reset)
        withExtendedLifetime(delegate) {}
    }

    @Test func closingWhileBusyHidesAndCleansUp() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        let state = try #require(delegate.windowController?.state)
        fixture.model.page = .terminal
        let local = stores.sessions.openLocal()
        window.orderFrontRegardless()
        try await fixture.waitUntil { state.visible && stores.sessions.focusedSession?.status == .connected }
        let watching = Watching(
            sessions: stores.sessions.sessions, model: fixture.model, window: state,
            isAppActive: { true }, isWindowKey: { true }
        )
        watching.update()
        watching.observe()
        var posted: [String] = []
        let poster = NoticePoster(app: fixture.app, post: { posted.append($0.id) }, withdraw: { _ in })
        fixture.bridge.on(.sessions) { poster.update(.session) }
        #expect(fixture.app.mockFeed(session: local, bytes: Data("\u{07}\u{1b}]0;watched\u{07}".utf8)))
        try await fixture.waitUntil { stores.sessions.focusedSession?.title == "watched" }
        #expect(posted.isEmpty)
        try await stores.editor.open(id: Fixture.Showcase.hosts[6], group: nil).get()
        let closeButton = try #require(window.standardWindowButton(.closeButton))
        fixture.bridge.on(.prompts) {
            guard !stores.prompts.snapshot.pending.isEmpty else { return }
            state.sheet = .editor
            #expect(window.attachedSheet == nil && closeButton.isEnabled)
            closeButton.performClick(nil)
        }
        #expect(delegate.applicationShouldTerminateAfterLastWindowClosed(NSApp))
        fixture.app.mockPromptNext(prompt: .password)
        let prompted = stores.sessions.connect(connection: Fixture.Showcase.hosts[4])
        try await fixture.waitUntil { delegate.mainWindowHidden }
        #expect(!window.isVisible && delegate.mainWindowHidden)
        #expect(!delegate.applicationShouldTerminateAfterLastWindowClosed(NSApp))
        #expect(state.sheet == nil && !stores.editor.snapshot.open)
        #expect(stores.prompts.snapshot.pending.isEmpty && delegate.promptPresenter?.sheet == nil)
        #expect(delegate.gate?.pending == false)
        try await fixture.waitUntil {
            if case .failed? = stores.sessions.snapshot.sessions.first(where: { $0.id == prompted })?.status { return true }
            return false
        }
        stores.sessions.focus(session: local)
        try await fixture.waitUntil { !state.visible }
        watching.update()
        #expect(fixture.app.mockFeed(session: local, bytes: Data([7])))
        try await fixture.waitUntil { posted.contains(local) }
        withExtendedLifetime(watching) {}
    }

    @Test func conflictWaitsWhileHiddenAndReturnsOnRaise() async throws {
        let s = try await TransfersHostTests.Scene.make()
        defer { s.close() }
        _ = try await s.download("notes.txt")
        let button = try #require(s.window.standardWindowButton(.closeButton))
        #expect(button.isEnabled)
        button.performClick(nil)
        #expect(s.delegate.mainWindowHidden && !s.window.isVisible)
        #expect(s.fixture.app.mockTransferStep(index: 0, step: .exists))
        try await s.until { s.transfers.snapshot.conflictCount > 0 }
        let conflict = try #require(s.transfers.pendingConflict)
        let presenter = try #require(s.delegate.conflictPresenter)
        presenter.update()
        #expect(presenter.sheet == nil)
        s.delegate.raise(page: nil)
        try await s.until { presenter.sheet?.sheetParent === s.window && presenter.sheet?.isVisible == true }
        let sheet = try #require(presenter.sheet)
        #expect(!button.isEnabled)
        button.performClick(nil)
        #expect(s.window.isVisible && !s.delegate.mainWindowHidden && s.window.attachedSheet === sheet)
        #expect(s.transfers.pendingConflict == conflict)
    }

    enum ConflictReopen: CaseIterable { case tray, dock, lockDuringSheetCreation }

    @Test(arguments: ConflictReopen.allCases)
    func reopeningDefersConflictUntilUnlock(_ route: ConflictReopen) async throws {
        let host = TestStatusHost()
        defer { host.close() }
        let s = try await TransfersHostTests.Scene.make(status: host)
        defer { s.close() }
        let fixture = s.fixture
        let presenter = try #require(s.delegate.conflictPresenter)
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        _ = try await s.download("notes.txt")
        s.window.performClose(nil)
        try #require(s.delegate.mainWindowHidden && !s.window.isVisible)
        try #require(fixture.app.mockTransferStep(index: 0, step: .exists))
        try await s.until { s.transfers.snapshot.conflictCount > 0 }
        let id = try #require(s.transfers.pendingConflict?.id)
        try #require(s.window.attachedSheet == nil)

        let makeSheet = presenter.makeSheet
        if route == .lockDuringSheetCreation {
            presenter.makeSheet = { content in
                let sheet = makeSheet(content)
                fixture.lockUnseen()
                return sheet
            }
        } else {
            fixture.lockUnseen()
        }
        if route == .tray {
            host.clicked?()
            try host.press("tray-open")
        } else {
            #expect(!s.delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: false))
        }
        presenter.makeSheet = makeSheet
        #expect(fixture.model.lockedNow)
        #expect(fixture.model.lock.locked == (route != .lockDuringSheetCreation))
        #expect(s.window.isVisible && !s.delegate.mainWindowHidden)
        #expect(s.window.attachedSheet == nil && presenter.sheet == nil)

        try await s.until { fixture.model.lock.locked && s.window.attachedSheet == nil }
        await fixture.model.unlock(password: "pw")
        try await s.until { !fixture.model.lock.locked && presenter.sheet?.sheetParent === s.window && presenter.sheet?.isVisible == true }
        #expect(s.transfers.pendingConflict?.id == id)
    }

    @Test func closeIsRefusedWhileQuitQuestionPending() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        stores.sessions.openLocal()
        var replies: [Bool] = []
        try #require(delegate.terminate { replies.append($0) } == .terminateLater)
        window.performClose(nil)
        #expect(window.isVisible && !delegate.mainWindowHidden)
        try await fixture.waitUntil { window.attachedSheet != nil }
        let alert = try #require(window.attachedSheet)
        window.performClose(nil)
        #expect(window.attachedSheet === alert && window.isVisible)
        window.endSheet(alert, returnCode: .alertSecondButtonReturn)
        try await fixture.waitUntil { replies == [false] }
    }

    @Test func idleCloseThenBusyAtTerminateAsksAndCancelKeepsWindowReopenable() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        window.performClose(nil)
        #expect(!window.isVisible && !delegate.mainWindowHidden)
        stores.sessions.openLocal()
        var replies: [Bool] = []
        try #require(delegate.terminate { replies.append($0) } == .terminateLater)
        try await fixture.waitUntil { window.isVisible && window.attachedSheet != nil }
        window.endSheet(try #require(window.attachedSheet), returnCode: .alertSecondButtonReturn)
        try await fixture.waitUntil { replies == [false] }
        window.orderOut(nil)
        #expect(!delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: true))
        try await fixture.waitUntil { window.isVisible }
    }

    @Test func reopenRaisesHiddenOrMiniaturizedWindow() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        var activations = 0
        var keyRequests: [NSWindow] = []
        let activate = delegate.activate
        let makeKeyAndOrderFront = delegate.makeKeyAndOrderFront
        delegate.activate = {
            activations += 1
            activate()
        }
        delegate.makeKeyAndOrderFront = {
            keyRequests.append($0)
            makeKeyAndOrderFront($0)
        }
        func checkReopen() async throws {
            activations = 0
            keyRequests = []
            #expect(!delegate.applicationShouldHandleReopen(NSApp, hasVisibleWindows: true))
            #expect(activations == 1)
            #expect(keyRequests == [window])
            try await fixture.waitUntil { !window.isMiniaturized && window.isVisible && !delegate.mainWindowHidden }
            try? await fixture.waitUntil { NSApp.isActive }
            guard NSApp.isActive else {
                print("Skipping OS key-window check because the test host remained inactive after reopening.")
                return
            }
            try await fixture.waitUntil { window.isKeyWindow }
        }
        stores.sessions.openLocal()
        window.performClose(nil)
        #expect(!window.isVisible && delegate.mainWindowHidden)
        try await checkReopen()
        window.miniaturize(nil)
        try await fixture.waitUntil { window.isMiniaturized }
        try await checkReopen()
    }

    @Test func lockedNoticeClickOnlyRaises() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        let first = stores.sessions.openLocal()
        let second = stores.sessions.openLocal()
        fixture.model.page = .settings
        window.orderOut(nil)
        #expect(!window.isVisible)
        fixture.lockUnseen()
        delegate.openNotice(first)
        #expect(window.isVisible && !delegate.mainWindowHidden)
        #expect(fixture.model.page == .settings && stores.sessions.focusedSession?.id == second)
    }

    @Test func certNoticeOpensTheHostCertsSection() async throws {
        _ = Keeper.window
        let (fixture, stores) = try await Fixture.stores(.management)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
        let window = try #require(delegate.windowController?.window)
        defer { window.close(); fixture.model.shutdown() }
        let host = Fixture.Showcase.hosts[0]
        fixture.model.page = .manage
        stores.sessions.connect(connection: host)
        stores.manage.watch(host)
        try await fixture.waitUntil(seconds: 8) { stores.manage.snapshot.status == .available }
        await stores.manage.refresh()
        try await fixture.waitUntil { fixture.model.certAlerts.contains { $0.connection == host } }
        let alert = try #require(fixture.model.certAlerts.first { $0.connection == host })
        fixture.model.page = .settings
        try await fixture.waitUntil { stores.manage.snapshot.connection.isEmpty }
        delegate.openNotice(alert.id)
        try await fixture.waitUntil {
            fixture.model.page == .manage && stores.manage.snapshot.connection == host
                && stores.manage.section == .certs && stores.manage.jump == nil
        }
    }

    @Test func sessionNoticeFocusesAndRaisesTerminal() async throws {
        let (fixture, stores, delegate, window) = try await windowScene()
        defer { window.close(); fixture.model.shutdown() }
        let first = stores.sessions.openLocal()
        stores.sessions.openLocal()
        fixture.model.page = .settings
        let state = try #require(delegate.windowController?.state)
        state.maximized.insert("terminal")
        window.performClose(nil)
        delegate.openNotice(first)
        #expect(window.isVisible && !delegate.mainWindowHidden)
        #expect(fixture.model.page == .terminal && stores.sessions.focusedSession?.id == first)
        #expect(!state.maximized.contains("terminal"))
    }

    @Test(arguments: [false, true]) func closeAndQuitWaitForImport(commit: Bool) async throws {
        _ = Keeper.window
        let fixture = try await Fixture.make(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let stores = Stores(app: fixture.app, model: fixture.model, bridge: fixture.bridge)
        let delegate = AppDelegate()
        delegate.present(fixture.model, stores: stores, saveFrame: false, reduceMotion: { false })
        let window = try #require(delegate.windowController?.window)
        let importer = stores.importer
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        try await importer.begin().get()
        let path = try #require(importer.snapshot.sources.first { $0.kind == .sshConfig }?.path)
        if commit { try await importer.read(kind: .sshConfig, path: path).get() }
        let call = commit ? MockCall.commitImport : MockCall.previewImport
        let entered = try fixture.holdNext(call)
        defer { _ = fixture.app.mockRelease(call: call) }
        let work = Task {
            if commit { return await importer.commit(target: .keep, using: AnsweringConfirmer(false)) { true } }
            try await importer.read(kind: .sshConfig, path: path).get()
        }
        try await fixture.waitUntil { importer.busy && fixture.app.mockCalls(call: call) > entered }

        window.performClose(nil)
        #expect(window.isVisible)
        #expect(importer.busy)
        var replies: [Bool] = []
        #expect(delegate.terminate { replies.append($0) } == .terminateLater)
        #expect(replies.isEmpty)
        #expect(fixture.app.mockRelease(call: call))
        try await work.value
        try await fixture.waitUntil { replies == [true] }
        #expect(importer.snapshot.step == (commit ? .done : .preview))
        #expect(delegate.terminate { replies.append($0) } == .terminateNow)

        window.performClose(nil)
        #expect(!window.isVisible)
        #expect(importer.snapshot.step == .choose)
    }

    @Test func growthStaysOnScreen() async throws {
        let (fixture, delegate) = try await present(Fixture.populated)
        defer { close(fixture, delegate) }
        let controller = delegate.windowController!
        let window = controller.window!
        let visible = window.screen!.visibleFrame
        window.setFrame(NSRect(x: visible.minX, y: visible.minY, width: visible.width + 400, height: 300), display: false)
        controller.windowDidChangeScreen(Notification(name: NSWindow.didChangeScreenNotification, object: window))
        #expect(visible.contains(window.frame))
        #expect(window.frame.height >= window.contentMinSize.height)
        #expect(window.frameAutosaveName.isEmpty)
    }

    private func frames() -> [String: String] {
        UserDefaults.standard.dictionaryRepresentation().filter { $0.key.hasPrefix("NSWindow Frame ") }.mapValues { "\($0)" }
    }

    private func contentSize(_ window: NSWindow) -> NSSize {
        window.contentRect(forFrameRect: window.frame).size
    }

    @Test func defaultSizeIsTheScaledDesignCappedToTheScreen() {
        let minimum = NSSize(width: 960, height: 600)
        let size = { MainWindowController.defaultContentSize(scale: 1, minimum: minimum, screen: $0) }
        #expect(size(nil) == NSSize(width: 1440, height: 900))
        #expect(size(NSSize(width: 2560, height: 1415)) == NSSize(width: 1440, height: 900))
        #expect(size(NSSize(width: 1440, height: 875)) == NSSize(width: 1440, height: 875))
        #expect(size(NSSize(width: 900, height: 550)) == NSSize(width: 960, height: 600))
        #expect(MainWindowController.defaultContentSize(scale: 0.8, minimum: minimum, screen: nil) == NSSize(width: 1152, height: 720))
    }

    @Test func trafficLightsFollowTheTopBar() async throws {
        let (fixture, delegate) = try await present(Fixture.populated)
        defer { close(fixture, delegate) }
        let controller = try #require(delegate.windowController)
        let window = try #require(controller.window)
        let settings = fixture.model.settings
        for scale: UInt32 in [100, 120, 90] {
            try await settings.setUiScale(scale)
            window.setContentSize(NSSize(width: 1200, height: 700))
            let theme = settings.theme
            try await fixture.waitUntil {
                window.layoutIfNeeded()
                guard let close = window.standardWindowButton(.closeButton) else { return false }
                return abs(close.convert(close.bounds, to: nil).minX - theme.spacing(4)) <= 0.5
            }
            let frames = try [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].map { type in
                let button = try #require(window.standardWindowButton(type))
                return button.convert(button.bounds, to: nil)
            }
            for frame in frames {
                #expect(abs(window.frame.height - frame.midY - CGFloat(theme.metrics.h44) / 2) <= 0.5)
            }
            #expect(abs(frames[0].minX - theme.spacing(4)) <= 0.5)
            #expect(abs(controller.state.leadingInset - frames[2].maxX - theme.spacing(3)) <= 0.5)
            let frame = try #require(window.contentView?.superview)
            for x in [frames[2].maxX + theme.spacing(4), window.frame.width / 2, window.frame.width - theme.spacing(4)] {
                let hit = frame.hitTest(NSPoint(x: x, y: window.frame.height - CGFloat(theme.metrics.h44) / 2))
                #expect(hit?.isDescendant(of: try #require(window.contentView)) == true)
            }
        }
    }

    @Test func firstOpenUsesTheDefaultSize() async throws {
        let name = "RokanTests-\(UUID().uuidString)"
        defer { NSWindow.removeFrame(usingName: name) }
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let controller = MainWindowController(model: fixture.model, content: EmptyView(), frameName: name)
        let window = controller.window!
        let screen = NSScreen.main?.visibleFrame.size
        let minimum = MainWindowController.minContentSize(metrics: fixture.model.settings.theme.metrics, screen: screen)
        #expect(contentSize(window) == MainWindowController.defaultContentSize(scale: CGFloat(fixture.model.settings.theme.metrics.scale), minimum: minimum, screen: screen))
        #expect(window.frameAutosaveName == name)
    }

    @Test(arguments: [NSSize(width: 1100, height: 700), NSSize(width: 500, height: 400)])
    func theAutosavedSizeIsRestored(saved: NSSize) async throws {
        _ = Keeper.window
        let name = "RokanTests-\(UUID().uuidString)"
        defer { NSWindow.removeFrame(usingName: name) }
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let first = try #require(MainWindowController(model: fixture.model, content: EmptyView(), frameName: name).window)
        let visible = NSScreen.main!.visibleFrame
        first.setFrame(NSRect(origin: visible.origin, size: saved), display: false)
        first.close()
        let reopened = try #require(MainWindowController(model: fixture.model, content: EmptyView(), frameName: name).window)
        defer { reopened.close() }
        let minimum = MainWindowController.minContentSize(metrics: fixture.model.settings.theme.metrics, screen: visible.size)
        #expect(contentSize(reopened) == NSSize(width: max(saved.width, minimum.width), height: max(saved.height, minimum.height)))
    }

    @Test func withoutFrameNameUsesTheDefaultAndSavesNothing() async throws {
        let before = frames()
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let controller = MainWindowController(model: fixture.model, content: EmptyView(), frameName: nil)
        let window = controller.window!
        let screen = NSScreen.main?.visibleFrame.size
        let minimum = MainWindowController.minContentSize(metrics: fixture.model.settings.theme.metrics, screen: screen)
        #expect(contentSize(window) == MainWindowController.defaultContentSize(scale: CGFloat(fixture.model.settings.theme.metrics.scale), minimum: minimum, screen: screen))
        window.setFrame(window.frame.insetBy(dx: 20, dy: 20), display: false)
        #expect(window.frameAutosaveName.isEmpty)
        #expect(frames() == before)
    }

    @Test func keyEquivalentsDispatch() async throws {
        let (fixture, delegate) = try await present(Fixture.populated)
        defer { close(fixture, delegate) }
        let settings = fixture.model.settings
        #expect(press("=", .command, keyCode: 24))
        try await fixture.waitUntil { settings.snapshot.uiScale == 110 }
        #expect(press("+", [.command, .shift], keyCode: 24))
        try await fixture.waitUntil { settings.snapshot.uiScale == 120 }
        #expect(press("0", .command, keyCode: 29))
        try await fixture.waitUntil { settings.snapshot.uiScale == 100 }
        #expect(press(",", .command, keyCode: 43))
        #expect(fixture.model.page == .settings)
    }

    @Test func menuFollowsChangedShortcuts() async throws {
        let (fixture, delegate) = try await present(Fixture.populated)
        defer { close(fixture, delegate) }
        let settings = fixture.model.settings
        let item = { (action: ShortcutAction) in self.viewMenu().items.first { $0.representedObject as? ShortcutAction == action && !$0.isHidden } }
        #expect(item(.find)?.keyEquivalent == "f")
        try await settings.setShortcut(.find, key: "G", modifiers: [.primary, .alt])
        try await fixture.waitUntil { item(.find)?.keyEquivalent == "g" && item(.find)?.keyEquivalentModifierMask == [.command, .option] }
        try await settings.setShortcut(.find, key: "", modifiers: [])
        try await fixture.waitUntil { item(.find)?.keyEquivalent == "" }
        #expect(viewMenu().items.contains { $0.keyEquivalent == "+" })
        try await settings.setShortcut(.zoomIn, key: "Z", modifiers: [.primary, .control])
        try await fixture.waitUntil { item(.zoomIn)?.keyEquivalent == "z" }
        #expect(!viewMenu().items.contains { $0.keyEquivalent == "+" })
        #expect(press("z", [.command, .control], keyCode: 6))
        try await fixture.waitUntil { settings.snapshot.uiScale == 110 }
        try await settings.setShortcut(.toggleSidebar, key: "+", modifiers: [.primary])
        try await fixture.waitUntil { item(.toggleSidebar)?.keyEquivalent == "=" }
        #expect(viewMenu().items.contains { $0.keyEquivalent == "+" && $0.representedObject as? ShortcutAction == .toggleSidebar })
    }

    @Test func aDocumentInFrontLeavesOnlyTheSharedMenuItems() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let front = Box(false)
        let target = MenuTarget(registry: ShortcutRegistry(), model: fixture.model, documentInFront: { front.value })
        let enabled = { (action: ShortcutAction) in
            let item = NSMenuItem()
            item.representedObject = action
            return target.validateMenuItem(item)
        }
        let (shared, others) = ([ShortcutAction.settings, .zoomIn, .zoomOut, .zoomReset], [ShortcutAction.find, .closeTab, .closePane, .newConnection])
        #expect((shared + others).allSatisfy(enabled))
        front.value = true
        #expect(shared.allSatisfy(enabled) && !others.contains(where: enabled))
    }

    @Test func menuFollowsLanguage() async throws {
        let (fixture, delegate) = try await present(Fixture.populated)
        defer { close(fixture, delegate) }
        let settings = fixture.model.settings
        try await settings.setLanguage(.tag(tag: "zh-Hans"))
        try await fixture.waitUntil { viewMenu().title == "显示" }
        #expect(press("=", .command, keyCode: 24))
        try await fixture.waitUntil { settings.snapshot.uiScale == 110 }
        try await settings.setLanguage(.tag(tag: "en"))
        try await fixture.waitUntil { viewMenu().title == "View" }
    }

    @Test func activityHeldWhilePinned() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        fixture.app.mockFailNext(call: MockCall.startPin)
        try await fixture.app.pins().pin(connection: id)
        try await fixture.waitUntil { stores.pins.snapshot.rows.first?.state == .failed }
        let calls = SystemCalls()
        let events = SystemEvents(center: NotificationCenter(), woke: {}, activity: calls.holder)
        events.observe(stores: stores, bridge: fixture.bridge)
        #expect(calls.begun == 1)
        try await fixture.app.pins().unpin(connection: id)
        try await fixture.waitUntil { calls.ended == 1 }
        try await fixture.app.pins().pin(connection: id)
        try await fixture.waitUntil { calls.begun == 2 }
        let ssh = stores.sessions.connect(connection: id)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.contains { $0.id == ssh && $0.status == .connected } }
        try await fixture.app.pins().unpin(connection: id)
        try await fixture.waitUntil { stores.pins.snapshot.rows.isEmpty }
        #expect(calls.begun == 2 && calls.ended == 1)
    }

    @Test func activityHeldForABackgroundConnection() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let id = Fixture.Showcase.hosts[0]
        let calls = SystemCalls()
        let events = SystemEvents(center: NotificationCenter(), woke: {}, activity: calls.holder)
        events.observe(stores: stores, bridge: fixture.bridge)
        #expect(calls.begun == 0)
        try await fixture.app.background().ask(connection: id)
        try await fixture.waitUntil { calls.begun == 1 }
        stores.hosts.disconnect(id: id)
        try await fixture.waitUntil { calls.ended == 1 }
    }

    @Test func wakeCallsSessionsAndBackgroundSystemWoke() {
        let center = NotificationCenter()
        var order: [String] = []
        let events = SystemEvents(center: center, woke: { order.append("sessions") }, backgroundWoke: { order.append("background") },
                                  activity: SystemCalls().holder)
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        #expect(order == ["sessions", "background"])
        withExtendedLifetime(events) {}
    }

    @Test func activityLifecycle() {
        let activities = SystemCalls()
        let events = SystemEvents(center: NotificationCenter(), woke: {}, activity: activities.holder)
        let ssh = SessionTarget.ssh(connection: "c", name: "web")
        events.update([], inBackground: false)
        #expect(activities.begun == 0)
        events.update([SessionView.sample("local", .local, .connected)], inBackground: false)
        #expect(activities.begun == 0)
        events.update([SessionView.sample("a", ssh, .connecting)], inBackground: false)
        #expect(activities.begun == 1)
        events.update([SessionView.sample("a", ssh, .connecting), SessionView.sample("b", ssh, .connected)], inBackground: false)
        #expect(activities.begun == 1)
        events.update([SessionView.sample("a", ssh, .exited(code: 0, agentRemoved: false)), SessionView.sample("b", ssh, .exited(code: nil, agentRemoved: false)), SessionView.sample("local", .local, .connected)], inBackground: false)
        #expect(activities.begun == 1)
        #expect(activities.ended == 1)
        events.update([], inBackground: false)
        #expect(activities.ended == 1)
    }

    @Test func wakeObserverRemoved() async throws {
        let center = NotificationCenter()
        let calls = SystemCalls()
        var events: SystemEvents? = SystemEvents(center: center, woke: { calls.woke += 1 }, activity: calls.holder)
        events?.update([SessionView.sample("a", .ssh(connection: "c", name: "web"), .connected)], inBackground: false)
        #expect(calls.begun == 1)
        events = nil
        #expect(calls.ended == 1)
        center.post(name: NSWorkspace.didWakeNotification, object: nil)
        try await Task.sleep(for: .milliseconds(100))
        #expect(calls.woke == 0)
    }
}
