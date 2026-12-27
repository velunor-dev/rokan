import AppKit
import os
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing
import UniformTypeIdentifiers

private final class PluginRecorder: ManageModel, @unchecked Sendable {
    let largeVersion = OSAllocatedUnfairLock<UInt64?>(initialState: nil)
    let pages = OSAllocatedUnfairLock(initialState: [UInt32]())
    let notice = OSAllocatedUnfairLock<String?>(initialState: nil)

    let verifyingPort = OSAllocatedUnfairLock(initialState: false)

    let submitted = OSAllocatedUnfairLock(initialState: false)

    override func submitPluginForm(ticket: UInt64, inputs: [PluginInput]) -> ManageWork {
        submitted.withLock { $0 = true }
        return super.submitPluginForm(ticket: ticket, inputs: inputs)
    }

    let refused = OSAllocatedUnfairLock(initialState: Set<ManageAction>())

    override func refusal(action: ManageAction) -> String? {
        refused.withLock { $0.contains(action) } ? "Busy" : super.refusal(action: action)
    }

    override func guardState() -> GuardState {
        var guardState = super.guardState()
        if verifyingPort.withLock({ $0 }) { guardState.verifying = "Checking the firewall" }
        return guardState
    }

    override func pluginsState() -> PluginsPane {
        var pane = super.pluginsState()
        if verifyingPort.withLock({ $0 }) { pane.portNote = "Plugin port note" }
        if let text = notice.withLock({ $0 }) { pane.notice = text }
        return pane
    }

    override func dismissPluginNotice() {
        notice.withLock { $0 = nil }
        super.dismissPluginNotice()
    }

    override func pluginPage() -> PluginPage? {
        guard let version = largeVersion.withLock({ $0 }) else { return super.pluginPage() }
        guard var page = super.pluginPage() else { return nil }
        for case .table(let query, let title, let load, let columns, _, _, let actions, let rowActions) in page.blocks {
            page.blocks = [.table(query: query, title: title, load: load, columns: columns, count: 1000, version: version,
                                  actions: actions, rowActions: rowActions)]
            break
        }
        return page
    }

    override func pluginRows(query: String, offset: UInt32, limit: UInt32) -> PluginRowBlock {
        guard let version = largeVersion.withLock({ $0 }) else { return super.pluginRows(query: query, offset: offset, limit: limit) }
        var result = super.pluginRows(query: query, offset: 0, limit: limit)
        result.version = version
        if let first = result.rows.first {
            pages.withLock { $0.append(offset) }
            result.rows = (offset..<(offset + limit)).map { PluginTableRow(key: String($0), cells: first.cells, note: nil) }
        }
        return result
    }

    let ports = OSAllocatedUnfairLock<[UInt32]?>(initialState: nil)
    let ticks = OSAllocatedUnfairLock<[Bool]?>(initialState: nil)
    let offsets = OSAllocatedUnfairLock(initialState: [UInt64]())

    override func answerPluginInstall(ticket: UInt64, accept: Bool, ports: [UInt32]) -> ManageWork {
        if accept { self.ports.withLock { $0 = ports } }
        return super.answerPluginInstall(ticket: ticket, accept: accept, ports: ports)
    }

    override func answerPluginUninstall(ticket: UInt64, accept: Bool, stopServices: Bool, removePackages: Bool, removeData: Bool) -> ManageWork {
        if accept { ticks.withLock { $0 = [stopServices, removePackages, removeData] } }
        return super.answerPluginUninstall(ticket: ticket, accept: accept, stopServices: stopServices, removePackages: removePackages, removeData: removeData)
    }

    override func pluginFile(ticket: UInt64, index: UInt32, offset: UInt64, limit: UInt32) -> OutputBlock {
        offsets.withLock { $0.append(offset) }
        return super.pluginFile(ticket: ticket, index: index, offset: offset, limit: min(limit, 511))
    }
}

@MainActor @Suite(.serialized) struct PluginsTests {
    @MainActor private struct Scene {
        let fixture: Fixture
        let stores: Stores
        let host = TestStatusHost()
        let recorder: PluginRecorder
        let store: ManageStore
        var pane: PluginsPane { store.model.pluginsState() }

        init(_ scene: PluginScene, width: CGFloat = 1240, index: Int = 0) async throws {
            (fixture, stores) = try await Fixture.stores(.management)
            recorder = PluginRecorder(unsafeFromHandle: fixture.app.manage().uniffiCloneHandle())
            store = ManageStore(recorder, bridge: fixture.bridge)
            let id = Fixture.Showcase.hosts[index]
            stores.sessions.connect(connection: id)
            store.watch(id)
            try await fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
            try #require(fixture.app.mockPlugins(connection: id, scene: scene))
            store.section = .plugins
            await store.refresh()
            host.window.setContentSize(NSSize(width: width, height: 540))
            show(ManagePage())
        }

        func configured(_ view: some View) -> some View {
            let window = WindowState()
            window.size = CGSize(width: 960, height: 600)
            return view.environment(store).environment(fixture.model).environment(fixture.model.settings).environment(window)
        }

        func show(_ view: some View) { host.present(NSHostingView(rootView: configured(view))) }

        func install(_ command: PluginCommand = .install, id: String = "postgresql") async throws -> PluginConfirm {
            let row = try #require(pane.rows.first { $0.button?.command == command && (command == .update || $0.id == id) })
            await store.wait(store.runPlugin(row.id, command))
            guard case .install(let confirm) = store.plugins.dialog else { throw Fixture.NoConnection() }
            show(PluginSheet(ticket: confirm.ticket))
            return confirm
        }

        func remove(_ command: PluginCommand = .uninstall) async throws -> PluginRemoval {
            await store.wait(store.runPlugin("postgresql", command))
            guard case .uninstall(let confirm) = store.plugins.dialog else { throw Fixture.NoConnection() }
            show(PluginSheet(ticket: confirm.ticket))
            return confirm
        }

        func page(_ id: String = "postgresql") async {
            await store.wait(store.selectPlugin(id))
            host.window.setContentSize(NSSize(width: 1240, height: 1300))
        }

        func form(_ action: String) async throws -> PluginForm {
            await store.wait(store.requestPluginAction(action))
            guard case .action(let form) = store.plugins.dialog else { throw Fixture.NoConnection() }
            show(PluginSheet(ticket: form.ticket))
            return form
        }

        func pressKey(_ key: String = "\r", code: UInt16 = 36) throws {
            func event(_ type: NSEvent.EventType) throws -> NSEvent {
                try #require(NSEvent.keyEvent(with: type, location: .zero, modifierFlags: [], timestamp: 0,
                                             windowNumber: host.window.windowNumber, context: nil,
                                             characters: key, charactersIgnoringModifiers: key, isARepeat: false, keyCode: code))
            }
            let down = try event(.keyDown)
            if key == "\r" { #expect(host.window.performKeyEquivalent(with: down)) }
            else {
                host.window.sendEvent(down)
                host.window.sendEvent(try event(.keyUp))
            }
        }

        func close() { host.close(); fixture.model.shutdown() }
    }

    @Test(arguments: [PluginScene.none, .stopped, .running, .runningScript, .installFailed, .updateFailed, .uninstallFailed, .damaged])
    func listShowsEveryStatus(_ scene: PluginScene) async throws {
        let s = try await Scene(scene)
        defer { s.close() }
        for row in s.pane.rows {
            let item = try #require(s.host.element("plugin-row-\(row.id)"))
            #expect(AX.name(item) == [row.name, row.statusText, row.note].compactMap { $0 }.joined(separator: ", "))
            #expect(row.listDot == (row.busy ? nil : DotState(row.dot)))
        }
    }

    @Test func aClickedRowHasTheFocusAndNoSystemRing() async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        let window = TerminalViewTests.KeyWindow(contentRect: NSRect(x: -20000, y: -20000, width: 1240, height: 540), styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.key = true
        defer { window.close() }
        window.contentView = NSHostingView(rootView: s.configured(ManagePage().focusRings()))
        window.orderFrontRegardless()
        try await s.fixture.waitUntil(laying: window.contentView) { AX.find("plugin-row-postgresql", in: window) != nil }
        let row = window.convertFromScreen(try #require(AX.frame("plugin-row-postgresql", in: window)))
        // SwiftUI keeps this private view for a focusable view whose ring the system may draw.
        func ringed() -> Bool {
            window.contentView?.layoutSubtreeIfNeeded()
            return window.contentView?.testDescendants.contains {
                String(describing: type(of: $0)).contains("FocusRing") && $0.convert($0.bounds, to: nil).insetBy(dx: -1, dy: -1).contains(row)
            } == true
        }
        func click() async throws {
            let point = NSPoint(x: row.midX, y: row.midY)
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                let event = try #require(NSEvent.mouseEvent(
                    with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                    context: nil, eventNumber: 0, clickCount: 1, pressure: 1
                ))
                FocusVisible.shared.note(event)
                window.sendEvent(event)
            }
            try await s.fixture.waitUntil {
                (window.firstResponder as? NSView).map { $0.convert($0.bounds, to: nil).insetBy(dx: -1, dy: -1).contains(NSPoint(x: point.x, y: point.y)) } == true
            }
        }
        try await click()
        try await Task.sleep(for: .milliseconds(200))
        #expect(!ringed())
        let tab = try #require(NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
            characters: "\t", charactersIgnoringModifiers: "\t", isARepeat: false, keyCode: 48
        ))
        try await s.fixture.waitUntil {
            FocusVisible.shared.note(tab)
            return ringed()
        }
        try await click()
        try await s.fixture.waitUntil { !ringed() }
    }

    @Test func uploadAndLostOutputCannotCopyPreviousText() async throws {
        var output = ManageStore.JobOutput()
        output.append(OutputBlock(version: 1, first: 0, next: 3, bytes: Data("old".utf8), truncated: true), stream: 5)
        output.append(OutputBlock(version: 1, first: 0, next: 3, bytes: Data(), truncated: true), stream: 5)
        #expect(output.text == "old")
        output.append(OutputBlock(version: 2, first: 0, next: 0, bytes: Data(), truncated: false), stream: 5)
        #expect(output.bytes.isEmpty && !output.truncated)

        let s = try await Scene(.running)
        defer { s.close() }
        await s.page()
        let plugins = s.store.plugins
        try await s.fixture.waitUntil { !plugins.output.bytes.isEmpty }
        var pane = plugins.pane
        pane.task?.hasOutput = false
        pane.task?.run = nil
        pane.task?.stream = 0
        pane.view = .task
        plugins.pane = pane
        #expect(s.host.element("plugin-copy-output").map(AX.enabled) == false)
        try s.host.press("plugin-tab-list")
        try await s.fixture.waitUntil { s.host.element("plugin-row-postgresql") != nil }
        #expect(plugins.pane.selected == nil && plugins.output.bytes.isEmpty)
        #expect(s.host.element("plugin-copy-output") == nil)
        try s.host.press("plugin-tab-postgresql")
        try await s.fixture.waitUntil { s.host.element("plugin-copy-output").map(AX.enabled) == true }
        #expect(plugins.pane.selected == "postgresql" && !plugins.output.bytes.isEmpty)
    }

    @Test func arrowsStartAtTheFocusedCommand() {
        let ids = ["first", "middle", "last"]
        for focus in [PluginList.Focus.row("middle"), .button("middle")] {
            #expect(ids.neighbour(of: focus.id, moving: .up, vertical: true) == "first")
            #expect(ids.neighbour(of: focus.id, moving: .down, vertical: true) == "last")
        }
    }

    @Test func announcementsFollowOneRunAndItsTab() async throws {
        let s = try await Scene(.running)
        defer { s.close() }
        await s.page()
        var pane = s.pane
        let old = PluginActivity(host: "a", pane: pane)
        let task = try #require(pane.task)
        let run = try #require(task.run)
        pane.task?.tone = .failed
        func announcement(_ host: String = "a") -> String? {
            PluginActivity(host: host, pane: pane).announcement(after: old)
        }
        #expect(announcement() == task.title)
        #expect(announcement("b") == nil)
        pane.task?.run = run + 1
        #expect(announcement() == nil)
        pane.task?.run = run
        pane.task?.id = "other"
        #expect(announcement() == nil)
        pane.task = nil
        pane.selected = nil
        pane.view = .list
        pane.notice = "Removed"
        #expect(announcement() == nil)
        let index = try #require(pane.rows.firstIndex { $0.id == task.id })
        pane.rows[index].tab = false
        #expect(!PluginActivity(host: "a", pane: pane).tabs.contains(task.id))
        #expect(announcement() == pane.notice)
        #expect(announcement("b") == nil)
    }

    @Test func onlyInstalledRowsOfferOpen() async throws {
        let s = try await Scene(.stopped)
        defer { s.close() }
        let plain = try #require(s.pane.rows.first { !$0.tab })
        let tab = try #require(s.pane.rows.first { $0.tab })
        for row in [plain, tab] {
            let element = try #require(s.host.element("plugin-row-\(row.id)"))
            let pressed = AX.get(element, "accessibilityPerformPress") as? Bool ?? false
            #expect(pressed == row.tab)
        }
        #expect(s.pane.selected == tab.id)
    }

    @Test func scaledReaderFitsTheWindow() async throws {
        let s = try await Scene(.none, width: 1280)
        defer { s.close() }
        try await s.fixture.model.settings.setUiScale(150)
        let files = try await s.install().files
        let window = WindowState()
        window.size = CGSize(width: 1280, height: 800)
        s.show(PluginReader(files: files, initial: files.files.first?.index, back: {}).environment(window))
        let frame = s.host.window
        let content = try #require(frame.contentView)
        try await s.fixture.waitUntil { s.host.element("plugin-reader-back") != nil }
        #expect(content.fittingSize.width <= window.size.width)
        let editor = try #require(content.testDescendants.first { $0 is NSTextView })
        let scroll = try #require(editor.enclosingScrollView)
        #expect(scroll.convert(scroll.bounds, to: content).maxX <= window.size.width)
    }

    @Test(arguments: [CGFloat(960), 1440])
    @available(macOS 15, *)
    func readerDoesNotShortenFileNames(_ width: CGFloat) async throws {
        let s = try await Scene(.none, width: width)
        defer { s.close() }
        let files = try await s.install().files
        #expect(files.files.contains { $0.path == "plugin.json" })
        let truncated = Box<Int?>(nil)
        s.show(PluginReader(files: files, initial: files.files.first?.index, back: {})
            .onPreferenceChange(Text.LayoutKey.self) { layouts in
                let count = layouts.filter { $0.layout.isTruncated }.count
                MainActor.assumeIsolated { truncated.value = count }
            })
        try await s.fixture.waitUntil { truncated.value != nil }
        #expect(truncated.value == 0)
    }

    @Test(arguments: ["list", "postgresql", "redis", "stopped"])
    func pluginActionsFitWithAlwaysVisibleScrollBars(_ page: String) async throws {
        let s = try await Scene(page == "stopped" ? .stopped : .refused, index: page == "redis" || page == "stopped" ? 4 : 0)
        defer { s.close() }
        if page != "list" {
            await s.page(page == "stopped" ? "redis" : page)
            try await s.fixture.waitUntil { s.host.element("plugin-block-" + L("plugin-view-services")) != nil }
        }
        let window = s.host.window
        window.setContentSize(CGSize(width: 908, height: 532))
        let view = try #require(window.contentView)
        view.layoutSubtreeIfNeeded()
        let scroll = try #require(view.testDescendants.compactMap { $0 as? NSScrollView }.max { $0.frame.width < $1.frame.width })
        scroll.scrollerStyle = .legacy
        NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
        await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
        view.layoutSubtreeIfNeeded()
        #expect(scroll.scrollerStyle == .overlay)
        let inset = s.fixture.model.settings.theme.spacing(2)
        let right = scroll.contentView.convert(scroll.contentView.bounds, to: nil).maxX - inset
        let prefixes = page == "list" ? ["plugin-button-"] : ["plugin-service-", "plugin-action-", "plugin-open-port-", "plugin-firewall-", "plugin-log-"]
        let actions = AX.all(in: window).filter { item in
            guard let id = AX.identifier(item) else { return false }
            return prefixes.contains { id.hasPrefix($0) }
        }
        #expect(!actions.isEmpty)
        for action in actions {
            #expect(window.convertFromScreen(AX.frame(action)).maxX <= right + 1, "\(AX.identifier(action) ?? "")")
        }
        #expect(scroll.subviews.contains { $0 is EdgeFade } == (page != "list"))
    }

    @Test func truncatedPluginNamesRemainReadable() async throws {
        let s = try await Scene(.many, width: 720)
        defer { s.close() }
        s.show(ManagePage().dropdownHost())
        let long = String(repeating: "postgresql-", count: 6)
        let tab = try #require(s.pane.rows.last { $0.tab })
        await s.store.wait(s.store.selectPlugin(tab.id))
        var pane = s.pane
        for i in pane.rows.indices {
            pane.rows[i].headline = long + long
            pane.rows[i].name = long + pane.rows[i].id
        }
        s.store.plugins.pane = pane
        func help(_ item: NSObject?) -> String {
            item.flatMap { AX.get($0, "accessibilityHelp", legacy: "AXHelp") as? String } ?? ""
        }
        func titleHelp(_ title: String) -> String {
            help(AX.all(in: s.host.window).first { AX.value($0) == title || AX.name($0) == title })
        }
        try await s.fixture.waitUntil { s.host.element("plugin-tab-\(tab.id)") != nil }
        #expect(help(s.host.element("plugin-tab-\(tab.id)")).contains(long + tab.id))
        #expect(titleHelp(long + long) == long + long)
        try s.host.press("panel-tab-more")
        let hidden = try #require(pane.rows.first { $0.tab })
        try await s.fixture.waitUntil { s.host.element("plugin-tab-\(hidden.id)") != nil }
        #expect(help(s.host.element("plugin-tab-\(hidden.id)")).contains(long + hidden.id))
        s.show(SheetHeader(title: long, closeIdentifier: "close", close: {}) { EmptyView() }.frame(width: 320))
        try await s.fixture.waitUntil { s.host.texts.contains(long) }
        try await s.fixture.waitUntil { titleHelp(long) == long }
    }

    @Test(arguments: [false, true])
    func headlineAlignsWithPageActions(_ update: Bool) async throws {
        let s = try await Scene(update ? .stopped : .refused, index: update ? 4 : 0)
        defer { s.close() }
        await s.page(update ? "redis" : "postgresql")
        try await s.fixture.waitUntil { s.host.element("plugin-block-" + L("plugin-view-services")) != nil }
        let items = AX.all(in: s.host.window)
        let action = try #require(items.filter { AX.identifier($0)?.hasPrefix("plugin-service-") == true }.max { AX.frame($0).maxX < AX.frame($1).maxX })
        let headline: NSObject
        if update {
            headline = try #require(s.host.element("plugin-button-redis"))
        } else {
            let stamp = try #require(s.store.plugins.page?.readAt)
            let label = L("plugin-view-read-at", ["time": dayTime(seconds: Int64(stamp), withSeconds: false)])
            headline = try #require(items.first { AX.value($0) == label })
        }
        #expect(abs(AX.frame(headline).maxX - AX.frame(action).maxX) <= 1)
    }

    @Test func onlyReaderSidebarFadesInsidePluginDialogs() async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        let confirm = try await s.install()
        let window = s.host.window
        func checkScrollers(fades: Int) async throws {
            let content = try #require(window.contentView)
            content.layoutSubtreeIfNeeded()
            let scrolls = content.testDescendants.compactMap { $0 as? NSScrollView }
            try #require(!scrolls.isEmpty)
            for scroll in scrolls { scroll.scrollerStyle = .legacy }
            NotificationCenter.default.post(name: NSScroller.preferredScrollerStyleDidChangeNotification, object: nil)
            await withCheckedContinuation { continuation in RunLoop.main.perform { continuation.resume() } }
            #expect(scrolls.allSatisfy { $0.scrollerStyle == .overlay })
            #expect(content.testDescendants.filter { $0 is EdgeFade }.count == fades)
        }
        try await checkScrollers(fades: 0)
        s.show(PluginReader(files: confirm.files, initial: nil, back: {}))
        try await checkScrollers(fades: 1)
    }

    @Test func serviceCommandsKeepTheirFullLabels() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await Scene(.refused, index: 4)
            defer { s.close() }
            try await s.fixture.speaking("ru") {
                await s.page("redis")
                s.host.window.setContentSize(CGSize(width: 908, height: 532))
                let settings = s.fixture.model.settings
                for command in ["restart", "stop"] {
                    let id = "plugin-service-valkey.service-" + command
                    try await s.fixture.waitUntil { s.host.element(id) != nil }
                    let action = try #require(s.host.element(id))
                    let ideal = NSHostingView(rootView: Button(AX.name(action)) {}
                        .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).environment(settings))
                    #expect(AX.frame(action).width + 1 >= ideal.fittingSize.width)
                }
            }
        }
    }

    @Test func dangerWarningStaysAboveTheButtonsWhileScrolling() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        var form = try await s.form("access")
        let message = try #require(form.message)
        let window = s.host.window
        window.setContentSize(CGSize(width: 960, height: 600))
        for i in 0..<12 {
            var field = form.fields[0]
            field.id = "extra-\(i)"
            form.fields.append(field)
        }
        s.show(PluginFormView(form: form, draft: PluginDraft(form, model: s.recorder)))
        let content = try #require(window.contentView)
        content.layoutSubtreeIfNeeded()
        let scroll = try #require(content.testDescendants.compactMap { $0 as? NSScrollView }.first)
        let document = try #require(scroll.documentView)
        try #require(document.frame.height > scroll.bounds.height)
        for y in [CGFloat.zero, document.frame.height - scroll.bounds.height] {
            document.scroll(CGPoint(x: 0, y: y))
            content.layoutSubtreeIfNeeded()
            let warning = try #require(AX.all(in: window).first { AX.value($0) == message || AX.name($0) == message })
            let frame = window.convertFromScreen(AX.frame(warning))
            #expect(frame.maxY <= scroll.convert(scroll.bounds, to: nil).minY)
            for id in ["plugin-form-cancel", "plugin-form-confirm"] {
                let button = window.convertFromScreen(try #require(AX.frame(id, in: window)))
                #expect(frame.minY > button.maxY && button.minY >= 0)
            }
            #expect(window.convertFromScreen(try #require(AX.frame("dialog-close", in: window))).maxY <= 600)
        }
    }

    @Test func unknownChoiceKeepsItsValueBehindThePlaceholder() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        var form = try await s.form("memory")
        let index = try #require(form.fields.firstIndex { $0.kind == .choice && !$0.freeText })
        form.fields[index].text = "other"
        let draft = PluginDraft(form, model: s.recorder)
        s.show(PluginFormView(form: form, draft: draft))
        let id = form.fields[index].id
        #expect(s.host.element("plugin-field-\(id)").map(AX.value) == L("plugin-view-choose"))
        #expect(draft.text(id) == "other")
        #expect(s.host.element("plugin-form-confirm").map(AX.enabled) == false)
    }

    @Test func conflictingWorkDisablesServiceAndPortCommands() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        s.recorder.refused.withLock { $0 = [.service(scope: .system, unit: "valkey.service", action: .restart), .firewall] }
        await s.page("redis")
        for id in ["plugin-service-valkey.service-restart", "plugin-open-port-0"] {
            let button = try #require(s.host.element(id))
            #expect(!AX.enabled(button))
        }
        #expect(s.host.element("plugin-service-valkey.service-stop").map(AX.enabled) == true)
    }

    @Test func staleLayoutCannotReadTheReplacementTable() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        s.recorder.largeVersion.withLock { $0 = 1 }
        await s.page()
        let page = try #require(s.store.plugins.page)
        s.show(PluginPageView(page: page))
        try await s.fixture.waitUntil { s.host.element("plugin-data-databases-0") != nil }
        s.recorder.pages.withLock { $0.removeAll() }
        s.recorder.largeVersion.withLock { $0 = 2 }
        await s.store.wait(s.store.model.refreshPluginPage())
        try #require(s.store.plugins.rows("databases")?.version == 2)
        s.host.window.contentView?.layoutSubtreeIfNeeded()
        #expect(s.recorder.pages.withLock { $0 }.isEmpty)
    }

    @Test func dialogFocusWaitsForItsOwnWindow() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        let other = TestStatusHost()
        defer { other.close() }
        let count = Box(0)
        s.show(Color.clear.initialDialogFocus { count.value += 1 })
        try await s.fixture.waitUntil { count.value == 1 }
        let center = NotificationCenter.default
        center.post(name: NSWindow.didBecomeKeyNotification, object: other.window)
        #expect(count.value == 1)
        center.post(name: NSWindow.didBecomeKeyNotification, object: s.host.window)
        center.post(name: NSWindow.didBecomeKeyNotification, object: s.host.window)
        #expect(count.value == 2)
    }

    @Test func failedInstallOffersANeutralRemovalButton() async throws {
        let s = try await Scene(.installFailed)
        defer { s.close() }
        let row = try #require(s.pane.rows.first { $0.dot == .alert })
        await s.page(row.id)
        let task = try #require(s.pane.task)
        let banner = PluginTaskBanner(task: task, page: false)
        let remove = try #require(banner.buttons.first { $0.identifier == "plugin-task-uninstall" })
        #expect(!remove.danger)
        try s.host.press(remove.identifier)
        try await s.fixture.waitUntil {
            if case .uninstall = s.store.plugins.dialog { return true }
            return false
        }
    }

    @Test func onlyAPageOffersItsTaskOutput() async throws {
        let s = try await Scene(.updateFailed, index: 4)
        defer { s.close() }
        await s.page("redis")
        let task = try #require(s.pane.task)
        try #require(task.hasOutput && s.pane.view == .page)
        #expect(s.host.element("plugin-toggle-output") != nil)
        s.store.plugins.pane.view = .notice(title: "Newer", detail: "", raw: nil, button: nil)
        s.host.window.contentView?.layoutSubtreeIfNeeded()
        try await s.fixture.waitUntil { s.host.element("plugin-toggle-output") == nil }
    }

    @Test func refusalStandsAboveTheButtonsInTheModelsWords() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page("postgresql")
        var form = try await s.form("create_role")
        let window = s.host.window
        window.setContentSize(CGSize(width: 960, height: 600))
        for i in 0..<12 {
            var field = form.fields[0]
            field.id = "extra-\(i)"
            form.fields.append(field)
        }
        for issue in [PluginText(message: "Another task is running", detail: nil), PluginText(message: "Not done:", detail: "role exists")] {
            form.issue = issue
            s.show(PluginFormView(form: form, draft: PluginDraft(form, model: s.recorder)))
            let content = try #require(window.contentView)
            content.layoutSubtreeIfNeeded()
            #expect(!AX.all(in: window).contains { AX.value($0) == L("plugin-view-refused") })
            let cancel = window.convertFromScreen(try #require(AX.frame("plugin-form-cancel", in: window)))
            for text in [issue.message, issue.detail].compactMap({ $0 }) {
                let shown = try #require(AX.all(in: window).first { AX.value($0) == text || AX.name($0) == text })
                let frame = window.convertFromScreen(AX.frame(shown))
                #expect(frame.minY > cancel.maxY && frame.maxY < 600)
            }
        }
    }

    @Test func tabsFollowTheList() async throws {
        let s = try await Scene(.many, width: 780)
        defer { s.close() }
        #expect(s.store.sections.last == .plugins)
        let rows = s.pane.rows.filter(\.tab)
        let tabs = try rows.prefix(2).map { row in try #require(s.host.element("plugin-tab-\(row.id)")) }
        #expect(AX.frame(tabs[0]).minX < AX.frame(tabs[1]).minX)
        #expect(AX.value(tabs[0]) == rows[0].statusText)
        #expect(s.host.element("panel-tab-more") != nil)
        let last = try #require(rows.last)
        await s.store.wait(s.store.model.selectPlugin(id: last.id))
        try await s.fixture.waitUntil { s.host.element("plugin-tab-\(last.id)") != nil }
    }

    @Test func otherPluginTaskDisablesInstall() async throws {
        let s = try await Scene(.running)
        defer { s.close() }
        let row = try #require(s.pane.rows.first { $0.button?.command == .install })
        let button = try #require(s.host.element("plugin-button-\(row.id)"))
        #expect(!AX.enabled(button))
        #expect(AX.get(button, "accessibilityHelp") as? String == row.button?.blocked)
    }

    @Test func sidebarCountTurnsToAlert() async throws {
        let s = try await Scene(.stopped)
        defer { s.close() }
        #expect(!s.store.alertCount(for: .plugins))
        #expect(s.fixture.app.mockPlugins(connection: s.store.snapshot.connection, scene: .damaged))
        await s.store.refresh()
        #expect(s.store.alertCount(for: .plugins))
        #expect(s.store.count(for: .plugins) == "1")
    }

    @Test(arguments: [CGFloat(908), 1240])
    func summaryHidesWhenNarrow(_ width: CGFloat) async throws {
        let s = try await Scene(.stopped, width: width)
        defer { s.close() }
        #expect(s.host.texts.contains(L("plugin-view-name")))
        #expect(s.host.texts.contains(L("plugin-view-summary")) == (width > 960))
    }

    @Test func fileChoiceReachesTheModel() async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        let picker = PickerDouble(nil)
        await s.store.pickPluginFile(picker)
        #expect(s.store.model.pluginDialog() == nil)
        picker.answer = "/missing/rokan-plugin.tar.gz"
        await s.store.pickPluginFile(picker)
        #expect(picker.asked.count == 2)
        #expect(picker.asked.allSatisfy { !$0.directory && $0.types == [.gzip] && !$0.showHidden })
        guard case .refused = s.store.model.pluginDialog() else { Issue.record("Missing file was not refused"); return }
    }

    @Test func damagedOffersRemoval() async throws {
        let s = try await Scene(.damaged)
        defer { s.close() }
        try s.host.press("plugin-row-postgresql")
        try await s.fixture.waitUntil { s.host.element("plugin-button-postgresql") != nil }
        try s.host.press("plugin-button-postgresql")
        try await s.fixture.waitUntil { s.store.model.pluginDialog() != nil }
    }

    @Test func languageChangeDrawsAgain() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let s = try await Scene(.stopped)
            defer { s.close() }
            let initial = s.pane.headline
            #expect(s.host.texts.contains(initial))
            try await s.fixture.speaking("zh-Hans") {
                try await s.fixture.waitUntil { s.pane.headline != initial && s.host.texts.contains(s.pane.headline) }
            }
        }
    }

    @Test(arguments: [PluginCommand.install, .update])
    func confirmIsDisabledUntilReady(_ command: PluginCommand) async throws {
        let s = try await Scene(command == .update ? .stopped : .none, index: command == .update ? 4 : 0)
        defer { s.close() }
        let confirm = try await s.install(command)
        #expect(!confirm.ready)
        let button = try #require(s.host.element("plugin-confirm"))
        #expect(!AX.enabled(button))
        #expect(AX.name(button) == confirm.spokenAction)
        try await s.fixture.waitUntil(seconds: 6) { s.host.element("plugin-confirm").map(AX.enabled) == true }
        #expect(s.store.plugins.dialog?.id == confirm.ticket)
    }

    @Test(arguments: [false, true])
    func returnDoesNotInstall(_ uninstall: Bool) async throws {
        let s = try await Scene(uninstall ? .stopped : .none)
        defer { s.close() }
        if uninstall {
            _ = try await s.remove()
        } else {
            _ = try await s.install()
            try await s.fixture.waitUntil(seconds: 6) { s.host.element("plugin-confirm").map(AX.enabled) == true }
        }
        let cancel = try #require(s.host.element(uninstall ? "plugin-uninstall-cancel" : "plugin-cancel"))
        #expect(AX.name(cancel) == L("ui-cancel"))
        try await s.fixture.waitUntil { AX.get(cancel, "isAccessibilityFocused", legacy: "AXFocused") as? Bool == true }
        try s.pressKey()
        #expect(s.store.plugins.dialog == nil)
        #expect(s.pane.task == nil)
        #expect(s.recorder.ports.withLock { $0 } == nil)
        #expect(s.recorder.ticks.withLock { $0 } == nil)
    }

    @Test(arguments: ["redis", "postgresql"])
    func portsStartUntickedAndAreSent(_ plugin: String) async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        let confirm = try await s.install(id: plugin)
        let port = try #require(confirm.ports.first)
        let id = "plugin-port-\(port.index)"
        let items = AX.all(in: s.host.window)
        let number = try #require(items.first { AX.value($0) == port.detail })
        let use = try #require(items.first { AX.value($0) == port.label })
        #expect(AX.frame(number).minX < AX.frame(use).minX)
        if plugin == "redis" {
            #expect(port.offered)
            #expect(AX.value(try #require(s.host.element(id))) == "0")
            try s.host.press(id)
        } else {
            #expect(!port.offered)
            #expect(port.detail.contains("10.0.0.0/8"))
            #expect(s.host.element(id) == nil)
        }
        try await s.fixture.waitUntil(seconds: 6) { s.host.element("plugin-confirm").map(AX.enabled) == true }
        try s.host.press("plugin-confirm")
        #expect(s.recorder.ports.withLock { $0 } == (plugin == "redis" ? [port.index] : []))
    }

    @Test func readerReturnsFocusToTheFileInTheInstallSheet() async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        s.fixture.model.page = .manage
        let frame = s.host.window
        frame.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        s.show(ManagePage().modifier(ManagePresentation())
            .environment(s.stores.hosts).environment(s.stores.sessions))
        frame.orderFrontRegardless()
        try s.host.press("plugin-button-postgresql")
        try await s.fixture.waitUntil { AX.find("plugin-cancel", in: frame.attachedSheet) != nil }
        let sheet = try #require(frame.attachedSheet)
        guard case .install(let confirm) = s.store.plugins.dialog else { throw Fixture.NoConnection() }
        let file = try #require(confirm.files.files.first { $0.path == "server.js" })
        let id = "plugin-file-\(file.index)"
        try await s.fixture.waitUntil(seconds: 6) { AX.find("plugin-confirm", in: sheet).map(AX.enabled) == true }
        let cancel = try #require(AX.find("plugin-cancel", in: sheet))
        #expect(AX.get(cancel, "isAccessibilityFocused") as? Bool == true)
        let button = try #require(AX.find(id, in: sheet))
        AX.press(button)
        try await s.fixture.waitUntil { AX.find("plugin-reader-back", in: sheet.attachedSheet) != nil }
        let reader = try #require(sheet.attachedSheet)
        let bytes = s.fixture.app.manage().pluginFile(ticket: confirm.ticket, index: file.index, offset: 0, limit: 65536).bytes
        try #require(!bytes.isEmpty)
        try await s.fixture.waitUntil { AX.texts(in: reader).contains(String(decoding: bytes, as: UTF8.self)) }
        #expect(s.recorder.offsets.withLock { $0.last } == UInt64(bytes.count))
        AX.press(try #require(AX.find("plugin-reader-back", in: reader)))
        try await s.fixture.waitUntil { sheet.attachedSheet == nil }
        #expect(frame.attachedSheet === sheet && s.store.plugins.dialog?.id == confirm.ticket)
        try await s.fixture.waitUntil {
            AX.find(id, in: sheet).map { AX.get($0, "isAccessibilityFocused", legacy: "AXFocused") as? Bool == true } == true
        }
        AX.press(try #require(AX.find("plugin-cancel", in: sheet)))
        try await s.fixture.waitUntil { frame.attachedSheet == nil && s.store.plugins.dialog == nil }
    }

    @Test func withdrawnTicketClosesDialogAndReader() async throws {
        let s = try await Scene(.none)
        defer { s.close() }
        let opening = try await s.install()
        s.show(PluginReader(files: opening.files, initial: opening.files.files[0].index, back: {}))
        try await s.fixture.waitUntil(seconds: 6) {
            if case .install(let current) = s.store.plugins.dialog { current.ready } else { false }
        }
        guard case .install(let old) = s.store.plugins.dialog else { Issue.record("Missing ready ticket"); return }
        try #require(s.host.element("plugin-reader-back") != nil)
        s.store.section = .services
        try await s.fixture.waitUntil { s.store.plugins.dialog == nil && s.host.element("plugin-reader-back") == nil }
        s.store.section = .plugins
        await s.store.refresh()
        let new = try await s.install()
        #expect(old.ticket != new.ticket)
        s.store.answerPluginInstall(old, accept: true, ports: [])
        #expect(s.store.plugins.dialog?.id == new.ticket)
        #expect(s.recorder.ports.withLock { $0 } == nil)
    }

    @Test(arguments: [[false, true, true], [true, false, false], [true, true, false]])
    func uninstallSendsTheTicks(_ ticks: [Bool]) async throws {
        let s = try await Scene(.stopped)
        defer { s.close() }
        let removal = try await s.remove()
        let choices = [removal.stopServices, removal.removePackages, removal.removeData]
        for (index, choice) in choices.enumerated() {
            try #require(choice.shown)
            if ticks[index] != choice.on { try s.host.press(["plugin-stop", "plugin-packages", "plugin-data"][index]) }
        }
        try await s.fixture.waitUntil {
            s.host.element("plugin-uninstall-confirm").map(AX.name) == (ticks[2] ? removal.confirmData : removal.confirm)
        }
        try s.host.press("plugin-uninstall-confirm")
        #expect(s.recorder.ticks.withLock { $0 } == ticks)
    }

    @Test func dataTickChangesTheButton() async throws {
        let s = try await Scene(.damaged)
        defer { s.close() }
        let removal = try await s.remove(.forceRemove)
        #expect(s.host.element("plugin-stop") == nil && s.host.element("plugin-packages") == nil)
        #expect(s.host.element("plugin-uninstall-confirm").map(AX.name) == removal.confirm)
        try s.host.press("plugin-data")
        try await s.fixture.waitUntil { s.host.element("plugin-uninstall-confirm").map(AX.name) == removal.confirmData }
    }

    @Test(arguments: [false, true])
    func refusalHasOneButton(_ conflict: Bool) async throws {
        let s = try await Scene(conflict ? .refused : .none)
        defer { s.close() }
        if conflict {
            await s.store.wait(s.store.runPlugin("postgresql", .reinstall))
            guard case .install(let confirm) = s.store.plugins.dialog else { Issue.record("Missing confirmation"); return }
            try await s.fixture.waitUntil(seconds: 6) {
                if case .install(let current) = s.store.plugins.dialog { current.ready } else { false }
            }
            await s.store.wait(s.store.model.answerPluginInstall(ticket: confirm.ticket, accept: true, ports: []))
        } else {
            await s.store.pickPluginFile(PickerDouble("/missing/rokan-plugin.tar.gz"))
        }
        guard case .refused(let ticket, _, _, _, let action, _) = s.store.plugins.dialog else { Issue.record("Missing refusal"); return }
        s.show(PluginSheet(ticket: ticket))
        #expect(s.host.element("plugin-refused-cancel") == nil)
        #expect(s.host.element("plugin-refused-confirm").map(AX.name) == action)
        try s.host.press("plugin-refused-confirm")
        #expect(s.store.plugins.dialog == nil)
    }

    @Test func cancelShowsItsReason() async throws {
        let s = try await Scene(.running)
        defer { s.close() }
        await s.store.wait(s.store.selectPlugin("postgresql"))
        try await s.fixture.waitUntil { s.pane.task?.buttons.first?.blocked != nil }
        let reason = try #require(s.pane.task?.buttons.first?.blocked)
        let cancel = try #require(s.host.element("plugin-task-cancel"))
        #expect(!AX.enabled(cancel))
        #expect(AX.get(cancel, "accessibilityHelp") as? String == reason)
    }

    @Test func comingBackShowsTheSameTask() async throws {
        let s = try await Scene(.running)
        defer { s.close() }
        let store = s.store
        await store.wait(store.selectPlugin("postgresql"))
        try await s.fixture.waitUntil { !store.plugins.output.bytes.isEmpty }
        let run = try #require(s.pane.task?.run)
        let text = store.plugins.output.text
        let original = store.snapshot.connection
        for away in ["tab", "section", "host"] {
            s.host.dismiss()
            switch away {
            case "tab":
                await store.wait(store.selectPlugin(nil))
            case "section":
                store.section = .services
            default:
                let other = Fixture.Showcase.hosts[4]
                s.stores.sessions.connect(connection: other)
                store.watch(other)
                try await s.fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
                store.watch(original)
                try await s.fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
            }
            store.section = .plugins
            await store.refresh()
            await store.wait(store.selectPlugin("postgresql"))
            try await s.fixture.waitUntil { s.pane.task?.run == run && store.plugins.output.text.contains(text) }
            s.show(ManagePage())
            #expect(s.host.element("plugin-copy-output") != nil)
        }
    }

    @Test(arguments: [PluginScene.installFailed, .updateFailed, .uninstallFailed, .damaged])
    func everyFailureOffersAWayOn(_ scene: PluginScene) async throws {
        let s = try await Scene(scene)
        defer { s.close() }
        let row = try #require(s.pane.rows.first { $0.dot == .alert })
        await s.store.wait(s.store.selectPlugin(row.id))
        if scene == .damaged {
            try await s.fixture.waitUntil { s.host.element("plugin-button-\(row.id)").map(AX.enabled) == true }
        } else {
            let task = try #require(s.pane.task)
            #expect(!task.buttons.isEmpty)
            for button in task.buttons {
                try await s.fixture.waitUntil { s.host.element("plugin-task-\(button.command)").map(AX.enabled) == true }
            }
            #expect(s.host.texts.contains(task.title))
        }
    }

    @Test func outputReplacesAndRestoresThePage() async throws {
        let s = try await Scene(.done)
        defer { s.close() }
        try await s.fixture.waitUntil { s.host.element("plugin-toggle-output") != nil }
        let heading = "plugin-block-" + L("plugin-view-services")
        try await s.fixture.waitUntil { s.host.element(heading) != nil }
        #expect(s.host.element("plugin-copy-output") == nil)
        try s.host.press("plugin-toggle-output")
        try await s.fixture.waitUntil { s.host.element("plugin-copy-output") != nil }
        #expect(s.host.element(heading) == nil)
        #expect(s.store.plugins.output.text.contains("Setting up postgresql"))
        try s.host.press("plugin-toggle-output")
        try await s.fixture.waitUntil { s.host.element("plugin-copy-output") == nil }
        try await s.fixture.waitUntil { s.host.element(heading) != nil }
    }

    @Test func taskAndNoticeDismissSeparately() async throws {
        let s = try await Scene(.done)
        defer { s.close() }
        let run = try #require(s.pane.task?.run)
        s.recorder.notice.withLock { $0 = "Notice" }
        s.store.plugins.pane = s.pane
        #expect(s.host.texts.contains("Notice"))
        s.store.dismissPluginTask(run: run + 1)
        #expect(s.pane.task?.run == run)
        let close = AX.all(in: s.host.window).filter { AX.name($0) == L("ui-close") }
        try #require(close.count == 2)
        AX.press(try #require(close.min { AX.frame($0).minY < AX.frame($1).minY }))
        #expect(s.pane.task == nil)
        #expect(s.pane.notice == "Notice")
        try await s.fixture.waitUntil { s.host.element("plugin-toggle-output") == nil }
        AX.press(try #require(AX.all(in: s.host.window).first { AX.name($0) == L("ui-close") }))
        #expect(s.pane.notice == nil)
    }

    @Test func blocksFollowThePageOrder() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        let headings = try #require(s.store.plugins.page).blocks.compactMap { block -> String? in
            switch block {
            case .services: L("plugin-view-services")
            case .table(_, let title, _, _, _, _, _, _), .status(_, let title, _, _, _): title
            case .ports: L("plugin-view-ports")
            case .logs: L("plugin-view-logs")
            case .actions: nil
            }
        }
        let frames = try headings.map { title in try #require(AX.frame("plugin-block-\(title)", in: s.host.window)?.minY) }
        #expect(frames.count >= 5)
        #expect(frames == frames.sorted(by: >))
        try s.host.press("plugin-service-postgresql.service-restart")
        try await s.fixture.waitUntil { s.store.pending?.action == .restart }
        #expect(s.store.pending?.service.unit == "postgresql.service")
    }

    @Test func blockStates() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        var page = try #require(s.store.plugins.page)
        let failure = PluginText(message: "Failed", detail: "Reason")
        let fact = PluginFact(id: "old", label: "Old", kind: .text, value: PluginCell(text: "Kept", quiet: false))
        for loaded in [false, true] {
            for failed in [false, true] {
                let load = PluginLoad(loading: !failed, loaded: loaded, failure: failed ? failure : nil, truncated: loaded ? "Cut" : nil)
                page.blocks = [.status(query: "status", title: "Facts", load: load, values: loaded ? [fact] : [], actions: [])]
                s.store.plugins.page = page
                let texts = s.host.texts
                #expect(texts.contains(L("plugin-view-reading")) == (!failed && !loaded))
                #expect(texts.contains("Reason") == failed)
                #expect(texts.contains("Kept") == loaded)
                #expect(texts.contains("Cut") == loaded)
            }
        }
        page.blocks = [.status(query: "status", title: "Facts", load: PluginLoad(loading: false, loaded: true, failure: nil, truncated: nil),
                               values: [], actions: [])]
        s.store.plugins.page = page
        #expect(s.host.texts.contains(L("plugin-view-empty")))
    }

    @Test func thousandRowsReadPagesOnly() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        s.recorder.largeVersion.withLock { $0 = 1 }
        await s.page()
        try await s.fixture.waitUntil {
            s.host.window.contentView?.layoutSubtreeIfNeeded()
            return !s.recorder.pages.withLock { $0.isEmpty }
        }
        #expect(Set(s.recorder.pages.withLock { $0 }) == [0])
        func table(in view: NSView) -> NSScrollView? {
            if let scroll = view as? NSScrollView, scroll.documentView?.frame.height ?? 0 > scroll.bounds.height { return scroll }
            for child in view.subviews {
                if let scroll = table(in: child) { return scroll }
            }
            return nil
        }
        let content = try #require(s.host.window.contentView)
        let scroll = try #require(table(in: content))
        let document = try #require(scroll.documentView)
        document.scroll(NSPoint(x: 0, y: document.frame.height * 0.9))
        try await s.fixture.waitUntil {
            content.layoutSubtreeIfNeeded()
            return s.recorder.pages.withLock { $0.last } == 800
        }
        #expect(Set(s.recorder.pages.withLock { $0 }) == [0, 800])
        let window = s.host.window
        func visibleRow() -> NSObject? {
            AX.all(in: window).first { item in
                AX.identifier(item)?.hasPrefix("plugin-data-databases-") == true &&
                    window.frame.insetBy(dx: 0, dy: 100).contains(AX.frame(item))
            }
        }
        try await s.fixture.waitUntil { visibleRow() != nil }
        let visible = try #require(visibleRow())
        let id = try #require(AX.identifier(visible))
        let position = AX.frame(visible).minY
        #expect(scroll.documentVisibleRect.minY > 0)
        s.recorder.pages.withLock { $0.removeAll() }
        s.recorder.largeVersion.withLock { $0 = 2 }
        await s.store.wait(s.store.model.refreshPluginPage())
        try await s.fixture.waitUntil {
            content.layoutSubtreeIfNeeded()
            return s.store.plugins.rows("databases")?.version == 2 && s.recorder.pages.withLock { $0.contains(800) }
        }
        #expect(s.recorder.pages.withLock { $0 } == [800])
        #expect(AX.frame(id, in: window)?.minY == position)
    }

    @Test func rowWithoutKeyHasNoActions() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        let row = try #require(s.store.plugins.rows("databases")?.row(at: 2))
        let note = try #require(row.note)
        let item = try #require(s.host.element("plugin-data-databases-2"))
        #expect(AX.name(item).contains(note))
        #expect((AX.get(item, "accessibilityCustomActions") as? [NSAccessibilityCustomAction] ?? []).isEmpty)
        let valid = try #require(s.host.element("plugin-data-databases-1"))
        let actions = try #require(AX.get(valid, "accessibilityCustomActions") as? [NSAccessibilityCustomAction])
        let action = try #require(actions.first)
        #expect(action.name.contains("billing"))
        #expect(AX.perform(action.name, on: valid))
        try await s.fixture.waitUntil { s.store.plugins.draft != nil }
        guard case .action(let form) = s.store.plugins.dialog else { Issue.record("Missing row action"); return }
        #expect(form.row == "billing" && form.danger)
    }

    @Test func threeRowActionsBecomeAMenu() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        let page = try #require(s.store.plugins.page)
        for case .table(let query, _, _, let columns, _, let version, let actions, let rowActions) in page.blocks {
            let extra = PluginAct(id: "third", title: "Third", danger: false, form: false, blocked: nil, busy: false)
            let widths = pluginColumns(table: .data(rowActions: true), kinds: columns.map(\.kind), width: 1240, scale: 1).map { CGFloat($0) }
            let commands = rowActions + actions + [extra]
            try #require(commands.count == 3 && commands.allSatisfy { !$0.busy })
            let row = PluginDataRow(query: query, version: version, index: 1, columns: columns, widths: widths,
                                    actions: commands, hovering: true)
            s.show(row.frame(maxHeight: .infinity).dropdownHost())
            let window = s.host.window
            let id = "plugin-more-\(query)-1"
            try await s.fixture.waitUntil { s.host.element(id) != nil }
            try s.host.press(id)
            let action = try #require(rowActions.first)
            try await s.fixture.waitUntil { s.host.texts.contains(extra.title) }
            let item = try #require(AX.all(in: window).first { AX.name($0) == action.title })
            AX.press(item)
            try await s.fixture.waitUntil { s.store.plugins.draft != nil }
            guard case .action(let form) = s.store.plugins.dialog else { Issue.record("Missing row action"); return }
            #expect(form.row == "billing")
            return
        }
        Issue.record("Missing table")
    }

    @Test func eachFieldKindHasItsControl() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        for action in ["access", "memory"] {
            let form = try await s.form(action)
            for field in form.fields where field.visible {
                let id = "plugin-field-\(field.id)"
                let element = try #require(s.host.element(id))
                #expect(AX.name(element) == field.label)
                #expect((s.host.element("\(id)-reveal") != nil) == (field.kind == .secret))
            }
            s.store.closePluginDialog(.action(form: form))
        }
    }

    @Test func formOpensWithLoadedValuesOnly() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        #expect(s.store.plugins.dialog == nil)
        var form = try await s.form("access")
        let port = try #require(s.host.element("plugin-field-port"))
        #expect(AX.value(port) == "6379")
        form.fields[1].text = "9999"
        form.fields[1].kind = .bool
        s.store.plugins.dialog = .action(form: form)
        #expect(s.host.element("plugin-field-port").map(AX.value) == "6379")
    }

    @Test func issueShowsAfterLeavingTheField() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        _ = try await s.form("create_role")
        let button = try #require(s.host.element("plugin-form-confirm"))
        #expect(!AX.enabled(button))
        let window = s.host.window
        try await s.fixture.waitUntil { window.firstResponder is NSTextView }
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText("bad name", replacementRange: editor.selectedRange())
        try await s.fixture.waitUntil { s.host.element("plugin-field-name").map(AX.value) == "bad name" }
        #expect(s.host.element("plugin-field-name-error") == nil)
        #expect(window.makeFirstResponder(nil))
        try await s.fixture.waitUntil { s.host.element("plugin-field-name-error") != nil }
        let field = try #require(window.contentView?.testDescendants.compactMap { $0 as? NSTextField }.first { $0.stringValue == "bad name" })
        #expect(window.makeFirstResponder(field))
        let editing = try #require(field.currentEditor() as? NSTextView)
        editing.insertText("orders", replacementRange: NSRange(location: 0, length: editing.string.utf16.count))
        try await s.fixture.waitUntil { s.host.element("plugin-field-name-error") == nil }
    }

    @Test func refusedFormKeepsItsInput() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        _ = try await s.form("create_role")
        let draft = try #require(s.store.plugins.draft)
        draft.edit("name", text: "billing")
        draft.edit("password", text: "private-test-pass")
        try await s.fixture.waitUntil { s.host.element("plugin-form-confirm").map(AX.enabled) == true }
        try s.pressKey()
        try await s.fixture.waitUntil { s.host.texts.contains(L("plugin-view-refused")) }
        #expect(s.host.element("plugin-field-name").map(AX.value) == "billing")
        #expect(draft.text("password") == "private-test-pass")
        #expect(!s.host.texts.contains("private-test-pass"))
    }

    @Test func secretIsHiddenAgainAndCleared() async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        let id = "plugin-field-password-reveal"
        for lock in [false, true] {
            let form = try await s.form("create_role")
            let draft = try #require(s.store.plugins.draft)
            let sheet = s.configured(PluginSheet(ticket: form.ticket))
            let content = NSHostingView(rootView: sheet.environment(\.controlActiveState, .key))
            s.host.present(content)
            let field = try #require(content.testDescendants.compactMap { $0 as? NSSecureTextField }.first)
            #expect(s.host.window.makeFirstResponder(field))
            let editor = try #require(field.currentEditor() as? NSTextView)
            editor.insertText("private-test-pass", replacementRange: editor.selectedRange())
            try await s.fixture.waitUntil { draft.text("password") == "private-test-pass" }
            #expect(s.host.element(id).map(AX.name) == SecretLabels.show)
            try s.host.press(id)
            try await s.fixture.waitUntil { s.host.element(id).map(AX.name) == SecretLabels.hide }
            #expect(!s.host.texts.contains("private-test-pass"))
            content.rootView = sheet.environment(\.controlActiveState, .inactive)
            try await s.fixture.waitUntil { s.host.element(id).map(AX.name) == SecretLabels.show }
            #expect(content.testDescendants.contains { $0 is NSSecureTextField })
            #expect(draft.text("password") == "private-test-pass")
            if lock { s.store.clearWindow() } else { try s.host.press("plugin-form-cancel") }
            #expect(draft.text("password").isEmpty)
            #expect(s.store.plugins.draft == nil)
        }
    }

    @Test(arguments: [("\r", UInt16(36)), ("\u{1b}", 53), (" ", 49)])
    func dangerFormKeysCancel(_ key: String, _ code: UInt16) async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        let form = try await s.form("access")
        #expect(form.danger)
        let cancel = try #require(s.host.element("plugin-form-cancel"))
        try await s.fixture.waitUntil { AX.get(cancel, "isAccessibilityFocused", legacy: "AXFocused") as? Bool == true }
        try s.pressKey(key, code: code)
        try await s.fixture.waitUntil { s.store.plugins.dialog == nil }
        #expect(!s.recorder.submitted.withLock { $0 })
    }

    @Test(arguments: [true, false])
    func logAndFirewallLinksChangeSection(_ log: Bool) async throws {
        let s = try await Scene(.refused)
        defer { s.close() }
        await s.page()
        try s.host.press(log ? "plugin-log-0" : "plugin-firewall-0")
        try await s.fixture.waitUntil { s.store.section == (log ? .logs : .firewall) }
    }

    @Test func portStepShowsThePluginNote() async throws {
        let s = try await Scene(.refused, index: 4)
        defer { s.close() }
        await s.page("redis")
        try s.host.press("plugin-open-port-0")
        try await s.fixture.waitUntil { s.store.firewallConfirmation != nil }
        let question = try #require(s.store.firewallConfirmation)
        s.recorder.verifyingPort.withLock { $0 = true }
        await s.store.wait(s.store.answerFirewall(question, accept: true))
        let note = try #require(s.store.plugins.pane.portNote)
        func checkNote() {
            #expect(s.host.texts.contains(note))
            #expect(AX.all(in: s.host.window).filter { AX.value($0) == note || AX.name($0) == note }.count == 1)
        }
        checkNote()
        try s.host.press("plugin-tab-list")
        try await s.fixture.waitUntil { s.host.element("plugin-row-redis") != nil }
        checkNote()
        s.store.plugins.pane.view = .notice(title: "Unavailable", detail: "", raw: nil, button: nil)
        checkNote()
    }
}
