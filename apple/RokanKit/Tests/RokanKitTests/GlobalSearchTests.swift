import AppKit
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor struct GlobalSearchTests {
    @Test func shortcutOpensCenteredPanelBeforeTyping() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        s.window.focusSearch()
        s.commitFrame()
        let input = try #require(s.field("global-search-input"))
        let editor = try #require(input.currentEditor() as? NSTextView)
        #expect(editor.isFieldEditor && editor.delegate === input && input.window?.firstResponder === editor)
        let frame = input.convert(input.bounds, to: s.hosting)
        #expect(frame.width > CGFloat(s.settings.theme.metrics.searchMaxWidth))
        let anchor = try #require(s.field("global-search")).convert(s.field("global-search")!.bounds, to: s.hosting)
        #expect(abs(frame.midX - min(max(anchor.midX, frame.width / 2), s.hosting.bounds.width - frame.width / 2)) < 2 * CGFloat(s.settings.theme.metrics.icon))
        #expect(s.window.hostSearch.actions == [.terminal, .create, .forward])
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(s.window.hostSearch.selected == 1)
        editor.doCommand(by: #selector(NSResponder.moveUp(_:)))
        #expect(s.window.hostSearch.selected == 0)
        editor.doCommand(by: #selector(NSResponder.cancelOperation(_:)))
        s.commitFrame()
        try await s.until { s.field("global-search-input") == nil }
    }

    @Test func resultsAndOpen() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let window = WindowState()
        let search = window.hostSearch
        search.update("db", hosts: stores.hosts)
        let expected = stores.hosts.globalSearch("db", current: nil)
        #expect(!expected.isEmpty)
        #expect(search.isOpen)
        #expect(search.results.map(HostSearch.identifier) == expected.map { "search-result-\($0.id)" })
        #expect(search.selected == 0)
        search.move(down: false)
        #expect(search.selected == 0)
        search.move(down: true)
        #expect(search.selected == 1)
        search.move(down: false)
        #expect(search.selected == 0)
        let (first, start) = (try #require(search.selectedResult), search.generation)
        search.update("zzz", hosts: stores.hosts)
        await search.open(
            first, from: start, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
            settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(stores.sessions.activeTab?.focused != nil)
        #expect(stores.sessions.snapshot.sessions.first.map { $0.target } == .ssh(connection: expected[0].id, name: expected[0].name))
        #expect(fixture.model.page == .terminal)
        #expect(search.query == "zzz")
        #expect(window.sheet == nil)
        search.update("db", hosts: stores.hosts)
        await search.open(
            try #require(search.selectedResult), from: search.generation, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(search.query == "")
        #expect(!search.isOpen)

        let missing = Fixture.Showcase.hosts[2]
        let name = try #require(stores.hosts.hosts.groupHosts(group: Fixture.Showcase.staging, offset: 0, limit: 200).hosts.first { $0.id == missing }?.name)
        search.update(name, hosts: stores.hosts)
        let index = try #require(search.results.firstIndex { $0.id == missing })
        for _ in 0..<index { search.move(down: true) }
        await search.open(
            try #require(search.selectedResult), from: search.generation, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(window.sheet == .editor)
        #expect(stores.editor.snapshot.id == missing)
        #expect(stores.sessions.snapshot.sessions.count == 2)
        #expect(search.query == "")
    }

    @Test func failedOpenKeepsQuery() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let window = WindowState()
        let search = window.hostSearch
        search.update("db", hosts: stores.hosts)
        let results = search.results
        let result = try #require(search.selectedResult)
        fixture.app.shutdown()
        await search.open(
            result, from: search.generation, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
            settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(search.query == "db")
        #expect(search.results == results)
        #expect(search.error == L("error-unavailable"))
        #expect(fixture.model.page != .terminal)
        search.update("d", hosts: stores.hosts)
        #expect(search.error == nil)
    }

    enum SearchChange: CaseIterable, Sendable {
        case requery, requeryOnFailure, clear, lock
    }

    @Test(arguments: SearchChange.allCases)
    func staleOpenLeavesTheCurrentSearchAlone(_ change: SearchChange) async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        if change == .lock { try await fixture.app.setPassword(current: nil, newPassword: "pw") }
        let window = WindowState()
        let search = window.hostSearch
        let host = SearchResult(kind: .host, id: Fixture.Showcase.hosts[2], name: "", detail: "", current: false, connected: false, latency: nil, lastUsed: "", size: "")
        if change != .requery { fixture.app.mockFailNext(call: MockCall.connection) }
        let entered = try fixture.holdNext(MockCall.connection)
        search.update("db", hosts: stores.hosts)
        let start = search.generation
        let opening = Task {
            await search.open(
                host, from: start, lock: fixture.model.lockGeneration,
                window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
                settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
            )
        }
        try await fixture.waitUntil { fixture.app.mockCalls(call: MockCall.connection) > entered }
        switch change {
        case .requery, .requeryOnFailure:
            search.update("d", hosts: stores.hosts)
        case .clear:
            search.clear()
        case .lock:
            await fixture.model.lockApp()
            try await fixture.waitUntil { fixture.model.lock.locked }
            await fixture.model.unlock(password: "pw")
            try await fixture.waitUntil { !fixture.model.lock.locked }
        }
        let results = search.results
        #expect(fixture.app.mockRelease(call: MockCall.connection))
        await opening.value
        let expected = switch change {
        case .requery, .requeryOnFailure: "d"
        case .clear: ""
        case .lock: "db"
        }
        #expect(search.query == expected)
        #expect(search.results == results)
        #expect(search.error == nil)
    }

    @Test func escapeClears() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        let search = WindowState().hostSearch
        search.update("db", hosts: stores.hosts)
        #expect(search.isOpen)
        search.clear()
        #expect(search.query == "")
        #expect(search.results.isEmpty)
        #expect(!search.isOpen)
        search.update("zzz", hosts: stores.hosts)
        #expect(search.isOpen)
        #expect(search.results.isEmpty)
    }

    @Test func unmatchedQueryNavigatesSuggestionsAndPrefillsHost() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        defer { fixture.model.shutdown() }
        let window = WindowState()
        let search = window.hostSearch
        search.update(" prod-cache ", hosts: stores.hosts)
        #expect(search.selectedAction == .create)
        search.move(down: true)
        search.move(down: true)
        #expect(search.selectedAction == .importer)
        search.move(down: false)
        #expect(search.selectedAction == .create)
        await window.newConnection(app: fixture.model, editor: stores.editor)
        #expect(stores.editor.snapshot.host == "prod-cache")
        #expect(!search.isOpen)
    }

    private func connected() async throws -> (Fixture, Stores, String) {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        let a = stores.sessions.connect(connection: try await fixture.firstConnectionID)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.first { $0.id == a }?.status == .connected }
        #expect(stores.commands.commands.send(session: a, line: "docker ps", click: .execute).sent)
        try await fixture.waitUntil { stores.commands.snapshot.entries.first?.line == "docker ps" }
        _ = fixture.app.mockOutbound(session: a)
        return (fixture, stores, a)
    }

    @Test func aQuickCommandAlwaysFillsEvenWhenMarkedForExecution() async throws {
        let (fixture, stores) = try await Fixture.stores(.showcase)
        defer { fixture.model.shutdown() }
        let window = WindowState()
        let settings = fixture.model.settings
        let search = window.hostSearch
        try await settings.saveQuickCommand(id: nil, name: "xx-saved", command: "df -h", group: "tools", click: .execute)
        search.update("xx-saved", hosts: stores.hosts)
        let item = try #require(search.selectedResult)
        #expect(item.kind == .quickCommand && item.detail == "xx-saved")
        await search.open(item, from: search.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
                          hosts: stores.hosts, editor: stores.editor, settings: settings, files: stores.files, sessions: stores.sessions)
        #expect(window.commandBar.text == "df -h" && !search.isOpen)
        #expect(HostSearch.Action.create.shortcut == .newConnection)
        #expect(settings.shortcut(.newConnection)?.key == "N")
    }

    @Test func openingACommandFillsTheBarAndSendsNothing() async throws {
        let (fixture, stores, a) = try await connected()
        defer { fixture.model.shutdown() }
        let window = WindowState()
        let search = window.hostSearch
        fixture.model.page = .overview
        search.update("docker", hosts: stores.hosts)
        let result = try #require(search.results.first { $0.kind == .command })
        await search.open(
            result, from: search.generation, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
            settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(fixture.model.page == .terminal)
        #expect(window.commandBar.text == "docker ps")
        #expect(!search.isOpen)
        window.commandBar.text = "mark"
        window.commandBar.submit(session: a, commands: stores.commands)
        #expect(String(decoding: fixture.app.mockOutbound(session: a), as: UTF8.self) == "mark\r")
    }

    @Test func aCommandActivatedBeforeALockFillsNothing() async throws {
        let (fixture, stores, _) = try await connected()
        defer { fixture.model.shutdown() }
        try await fixture.app.setPassword(current: nil, newPassword: "pw")
        let window = WindowState()
        let search = window.hostSearch
        fixture.model.page = .overview
        search.update("docker", hosts: stores.hosts)
        let result = try #require(search.results.first { $0.kind == .command })
        let (start, lock) = (search.generation, fixture.model.lockGeneration)
        await fixture.model.lockApp()
        try await fixture.waitUntil { fixture.model.lock.locked }
        await search.open(
            result, from: start, lock: lock, window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
            settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(window.commandBar.text.isEmpty)
        #expect(fixture.model.page == .overview)
    }

    private func browsing() async throws -> (Fixture, Stores, String) {
        let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
        let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await fixture.waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected && stores.files.session == session
        }
        #expect(await stores.files.open(session: session).message == nil)
        try await fixture.waitUntil { stores.files.snapshot.status == .ready }
        try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
        return (fixture, stores, session)
    }

    private func revealed(_ window: WindowState, _ stores: Stores) async throws {
        let due = try #require(window.files.revealing)
        let step = try #require(window.files.revealStep(store: stores.files, sessions: stores.sessions))
        #expect(step == .run(due))
        let work = try #require(window.files.reveal(step, store: stores.files, status: window.filesStatus))
        #expect(window.files.revealing == nil)
        await work()
    }

    private func type(_ query: String, in s: ShellScene) async throws -> NSTextView {
        s.window.focusSearch()
        try await s.until { s.field("global-search-input")?.currentEditor() != nil }
        let editor = try #require(s.field("global-search-input")?.currentEditor() as? NSTextView)
        editor.insertText(query, replacementRange: NSRange(location: NSNotFound, length: 0))
        return editor
    }

    @Test func theCurrentHostFollowsTheFocusWhileTheListIsOpen() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        try await s.fixture.app.monitor().setEnabled(enabled: false)
        let hosts = Array(Fixture.Showcase.hosts.prefix(2))
        let sessions = s.stores.sessions
        for host in hosts { sessions.connect(connection: host) }
        try await s.until { sessions.snapshot.sessions.filter { $0.status == .connected }.count == 2 }
        _ = try await type(".", in: s)
        let current = { s.window.hostSearch.results.filter(\.current).map(\.id) }
        try await s.until { current() == [hosts[1]] }
        sessions.selectTab(tab: sessions.snapshot.tabs[0].id)
        try await s.until { current() == [hosts[0]] }
    }

    @Test func searchShowcaseIncludesTwoFilesWithSizes() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let place = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0])
        let directory = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try await s.stores.transfers.download(at: place, rows: ["notes.txt", "backup.tar.gz"], to: directory.path).get()
        let query = "/home/mock/"
        let files = { s.stores.files.search(query).filter { $0.kind == .file && !$0.size.isEmpty } }
        try await s.fixture.waitUntil { files().count == 2 }
        let expected = files()
        let editor = try await type(query, in: s)
        AX.enable(true)
        defer { AX.enable(false) }
        try await s.until {
            expected.allSatisfy { AX.frame(HostSearch.identifier($0), in: s.frame)?.isEmpty == false }
        }
        #expect(s.window.hostSearch.results == expected)
        #expect(AX.find("search-action-terminal", in: s.frame) == nil)
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        #expect(s.window.hostSearch.selectedResult == expected.last)
    }

    @Test func keyboardNavigationKeepsResultsBelowThePinnedHeader() async throws {
        let s = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        let editor = try await type(".", in: s)
        let search = s.window.hostSearch
        try await s.until { search.results.count > 10 && AX.find("search-group-ui-search-hosts", in: s.frame) != nil }
        let results = search.results
        for down in [true, false] {
            for _ in 1..<results.count {
                editor.doCommand(by: down ? #selector(NSResponder.moveDown(_:)) : #selector(NSResponder.moveUp(_:)))
            }
            let hit = try #require(down ? results.last : results.first)
            let key = HostSearch.identifier(hit)
            let header = "search-group-" + HostSearch.group(hit)
            #expect(search.selectedResult == hit)
            try await s.until {
                guard let row = AX.frame(key, in: s.frame), let group = AX.frame(header, in: s.frame) else { return false }
                return !row.isEmpty && row.maxY <= group.minY + 1 && row.minY >= group.maxY - CGFloat(s.settings.theme.metrics.h40) * 10 - 1
            }
        }
    }

    @Test func filesPrecedeCommandsAndOpenInTheirSession() async throws {
        let (fixture, stores, session) = try await browsing()
        defer { fixture.model.shutdown() }
        let files = stores.files
        #expect(await files.go(session: session, path: "/home/mock/releases/41").message == nil)
        #expect(await files.go(session: session, path: "/home/mock").message == nil)
        let place = try #require(files.place)
        #expect(await stores.transfers.download(at: place, rows: ["notes.txt"], to: "/tmp/rokan-test-downloads").message == nil)
        try await fixture.waitUntil { files.search("notes").count == 1 && files.search("41").count == 1 }
        let window = WindowState()
        let search = window.hostSearch
        #expect(stores.commands.commands.send(session: session, line: "docker ps", click: .execute).sent)
        stores.containers.watch(Fixture.Showcase.hosts[0])
        defer { stores.containers.unwatch() }
        try await fixture.waitUntil { !stores.commands.snapshot.entries.isEmpty && stores.containers.snapshot.status == .ready }
        search.update("o", hosts: stores.hosts)
        let kinds = search.results.map { $0.kind == .folder ? .file : $0.kind }
        #expect(kinds.reduce(into: [SearchKind]()) { if $0.last != $1 { $0.append($1) } } == [.host, .file, .command, .container])
        search.update("notes", hosts: stores.hosts)
        let file = try #require(search.results.last)
        #expect(file.kind == .file)
        #expect(file.name == "notes.txt")
        #expect(!file.size.isEmpty)
        #expect(HostSearch.fileDetail(file).hasSuffix(" · /home/mock/"))
        var deep = file
        deep.detail = "db · /etc/pgsql/16/main/notes.txt"
        #expect(HostSearch.fileDetail(deep) == "db · /etc/…/16/main/")
        deep.detail = "db · /notes.txt"
        #expect(HostSearch.fileDetail(deep) == "db · /")

        #expect(await files.go(session: session, path: "/home/mock/releases").message == nil)
        fixture.model.page = .overview
        await search.open(
            file, from: search.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: files, sessions: stores.sessions
        )
        #expect(!search.isOpen)
        #expect(fixture.model.page == .terminal)
        #expect(stores.sessions.snapshot.sessions.count == 1)
        #expect(window.files.revealing == FilesPanelModel.Reveal(session: session, id: file.id))
        try await revealed(window, stores)
        #expect(files.snapshot.path == "/home/mock")
        #expect(files.selection == ["notes.txt"])
        #expect(window.filesStatus.error == nil)

        let folder = try #require(files.search("41").first)
        #expect(folder.kind == .folder)
        await search.open(
            folder, from: search.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: files, sessions: stores.sessions
        )
        try await revealed(window, stores)
        #expect(files.snapshot.path == "/home/mock/releases/41")
        #expect(files.selection.isEmpty)

        window.files.queue(FilesPanelModel.Reveal(session: session, id: file.id))
        let step = try #require(window.files.revealStep(store: files, sessions: stores.sessions))
        let stale = try #require(window.files.reveal(step, store: files, status: window.filesStatus))
        window.files.forgetReveal()
        await stale()
        #expect(files.snapshot.path == "/home/mock")
        #expect(files.selection.isEmpty)
    }

    @Test func shownRowsFollowHostsAndReadingsAndKeepTheSelection() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        let search = s.window.hostSearch
        let editor = try await type("db", in: s)
        try await s.until { search.results.count > 2 }
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        editor.doCommand(by: #selector(NSResponder.moveDown(_:)))
        let picked = try #require(search.selectedResult)
        let (navigation, generation) = (search.navigation, search.generation)
        #expect(picked.kind == .host && !picked.connected && search.selected == 2)
        _ = s.stores.sessions.connect(connection: picked.id)
        try await s.until { search.selectedResult?.connected == true && search.selectedResult?.latency != nil }
        #expect(search.selectedResult?.id == picked.id && search.selected < 2)
        #expect(search.navigation == navigation && search.generation == generation)
    }

    @Test func resultsGroupByKind() {
        func result(_ kind: SearchKind, _ id: String, current: Bool = false, connected: Bool = false) -> SearchResult {
            SearchResult(kind: kind, id: id, name: id, detail: "", current: current, connected: connected, latency: nil, lastUsed: "", size: "")
        }
        let results = [
            result(.host, "current", current: true), result(.host, "a", connected: true), result(.host, "b"),
            result(.folder, "d"), result(.file, "e"), result(.quickCommand, "q"), result(.command, "c"),
        ]
        #expect(HostSearch.sections(results) == [0..<1, 1..<3, 3..<5, 5..<6, 6..<7])
        #expect(results.map(HostSearch.group) == [
            "ui-search-current", "ui-search-hosts", "ui-search-hosts", "ui-search-files", "ui-search-files", "ui-quick", "ui-search-commands",
        ])
        #expect(HostSearch.sections([]).isEmpty)
    }

    @Test func aRevealWaitingForAClosedSessionFails() async throws {
        let (fixture, stores, session) = try await browsing()
        defer { fixture.model.shutdown() }
        let files = stores.files
        #expect(await files.go(session: session, path: "/home/mock/logs").message == nil)
        let logs = try #require(files.search("logs").first)
        let window = WindowState()
        let waiting = FilesPanelModel.Reveal(session: session, id: logs.id)
        window.files.queue(waiting)
        stores.sessions.closeSession(session: session)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.isEmpty }
        window.files.leave(session: files.session, sessions: stores.sessions)
        let step = try #require(window.files.revealStep(store: files, sessions: stores.sessions))
        #expect(step == .fail(waiting, L("session-not-found")))
        #expect(window.files.reveal(step, store: files, status: window.filesStatus) == nil)
        #expect(window.filesStatus.error == L("session-not-found"))
        #expect(window.files.revealing == nil)
    }

    @Test func aGonePathShowsTheErrorAndLeavesTheSearch() async throws {
        let (fixture, stores, session) = try await browsing()
        defer { fixture.model.shutdown() }
        let files = stores.files
        #expect(await files.go(session: session, path: "/home/mock/releases/41").message == nil)
        #expect(await files.go(session: session, path: "/home/mock/releases").message == nil)
        #expect(await files.delete(at: try #require(files.place), revision: files.snapshot.revision, rows: ["41"]).message == nil)
        let gone = try #require(files.search("41").first)
        let window = WindowState()
        await window.hostSearch.open(
            gone, from: window.hostSearch.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: files, sessions: stores.sessions
        )
        try await revealed(window, stores)
        #expect(window.filesStatus.error == L("error-file-not-found"))
        #expect(files.snapshot.path == "/home/mock/releases")
        #expect(files.search("41").isEmpty)
    }

    @Test func aFileOfADeletedConnectionFailsAndLeavesTheResults() async throws {
        let (fixture, stores, session) = try await browsing()
        defer { fixture.model.shutdown() }
        let files = stores.files
        #expect(await files.go(session: session, path: "/home/mock/logs").message == nil)
        let window = WindowState()
        let search = window.hostSearch
        search.update("logs", hosts: stores.hosts)
        let logs = try #require(search.results.first { $0.kind == .folder })
        stores.sessions.closeSession(session: session)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.isEmpty }
        let hosts = Fixture.Showcase.hosts
        #expect(await stores.hosts.delete(ids: [hosts[3], hosts[0]], keep: []).message == nil)
        await search.open(
            logs, from: search.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: files, sessions: stores.sessions
        )
        #expect(search.error == L("error-file-not-found"))
        #expect(search.isOpen)
        #expect(!search.results.contains { $0.kind == .folder })
        #expect(stores.sessions.snapshot.sessions.isEmpty)
    }

    @Test func aFileWithoutAConnectedSessionOpensATab() async throws {
        let (fixture, stores, session) = try await browsing()
        defer { fixture.model.shutdown() }
        let files = stores.files
        #expect(await files.go(session: session, path: "/home/mock/logs").message == nil)
        let logs = try #require(files.search("logs").first)
        stores.sessions.closeSession(session: session)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.isEmpty }
        let window = WindowState()
        await window.hostSearch.open(
            logs, from: window.hostSearch.generation, lock: fixture.model.lockGeneration, window: window, app: fixture.model,
            hosts: stores.hosts, editor: stores.editor, settings: fixture.model.settings, files: files, sessions: stores.sessions
        )
        let opened = try #require(stores.sessions.snapshot.sessions.first)
        #expect(opened.id != session)
        let waiting = FilesPanelModel.Reveal(session: opened.id, id: logs.id)
        #expect(window.files.revealing == waiting)
        try await fixture.waitUntil { opened.id == files.session }
        window.files.leave(session: files.session, sessions: stores.sessions)
        #expect(window.files.revealing == waiting)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.first?.status == .connected }
        #expect(window.files.revealStep(store: files, sessions: stores.sessions) == nil)
        #expect(await files.open(session: opened.id).message == nil)
        try await revealed(window, stores)
        #expect(files.snapshot.path == "/home/mock/logs")

        window.files.queue(waiting)
        window.files.leave(session: nil, sessions: stores.sessions)
        #expect(window.files.revealing == nil)
    }

    @Test func openingACommandWithoutTerminalsKeepsTheText() async throws {
        let (fixture, stores, a) = try await connected()
        defer { fixture.model.shutdown() }
        stores.sessions.closeSession(session: a)
        try await fixture.waitUntil { stores.sessions.snapshot.sessions.isEmpty }
        let window = WindowState()
        let search = window.hostSearch
        search.update("docker", hosts: stores.hosts)
        let result = try #require(search.results.first { $0.kind == .command })
        await search.open(
            result, from: search.generation, lock: fixture.model.lockGeneration,
            window: window, app: fixture.model, hosts: stores.hosts, editor: stores.editor,
            settings: fixture.model.settings, files: stores.files, sessions: stores.sessions
        )
        #expect(fixture.model.page == .terminal)
        #expect(window.commandBar.text == "docker ps")
    }
}
