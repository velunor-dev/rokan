import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) final class ContainersPageTests {
    private let scene: ShellScene
    private var store: ContainersStore { scene.stores.containers }

    init() async throws {
        scene = try await ShellScene.make(page: .containers)
        AX.enable(true)
    }

    isolated deinit {
        AX.enable(false)
        scene.close()
    }

    @Test static func navigationAndKeyboardOrder() {
        let pages = TopBar.pages(tabs: 2, transfers: 1, forwards: 1).map(\.value)
        #expect(pages.neighbour(of: .transfers, moving: .right) == .containers)
        #expect(pages.neighbour(of: .forwards, moving: .left) == .manage && pages.neighbour(of: .containers, moving: .right) == .manage)
        #expect(ContainersPage.tabs.neighbour(of: .images, moving: .right) == .volumes)
        #expect(ContainersPage.tabs.neighbour(of: .containers, moving: .left) == nil)
    }

    @Test func singleResourceActionsShareTheInspectorHeader() async throws {
        func checkHeader(_ key: String) async throws {
            let title = L(key)
            func action() -> NSObject? {
                AX.all(in: AX.find("dock-trailing", in: scene.frame)).first { AX.name($0) == title }
            }
            try await scene.until { action() != nil }
            let button = AX.frame(try #require(action()))
            let collapse = try #require(AX.frame("dock-trailing-collapse", in: scene.frame))
            #expect(button.midY == collapse.midY && button.maxX <= collapse.minX)
        }
        try await scene.until { store.selected?.name == "app-web" }
        let ids = store.rows.map(\.id)
        let next = try #require(ids.neighbour(of: store.selection ?? "", moving: .down, vertical: true))
        store.select(next)
        try await scene.until { store.snapshot.details?.name == "app-worker" }
        #expect(store.logs.id == next)
        try await scene.until { AX.texts(in: scene.frame).contains(L("ui-container-update")) }
        for tab: RokanCore.Tab in [.images, .volumes, .networks] {
            store.changeTab(tab)
            try await scene.until { store.snapshot.tab == tab && store.visibleIDs.count == 5 }
            #expect(store.selection == store.visibleIDs.first && store.logs.id.isEmpty)
            if tab == .volumes {
                try await checkHeader("containers-remove-volume")
                store.select(try #require(store.volumes.first { $0.mounts.isEmpty }).volume.name)
                try await scene.until { AX.texts(in: scene.frame).contains(L("ui-container-no-users")) }
            }
            if tab == .networks { try await checkHeader("containers-remove-network") }
        }
        store.changeTab(.images)
        try await scene.until { AX.find("container-image-pull", in: scene.frame) != nil }
        let dangling = try #require(store.images.first { $0.image.dangling })
        let row = try #require(AX.find("container-row-\(dangling.rowId)", in: scene.frame))
        let name = AX.name(row)
        #expect(name.contains("<none>:<none>") && name.contains(L("ui-container-dangling")))
        #expect(name.contains("e7a13f58c204"))
        let create = try #require(AX.frame("container-image-create", in: scene.frame))
        let pull = try #require(AX.frame("container-image-pull", in: scene.frame))
        #expect(create.midY == pull.midY && create.maxX <= pull.minX && AX.find("container-image-more", in: scene.frame) != nil)
        #expect(AX.find("container-image-delete", in: scene.frame) == nil)
        #expect(ContainerTable.titles(.images)[2] == L("ui-container-size"))
        scene.fixture.model.page = .overview
        try await scene.until { store.snapshot.status == .idle }
    }

    @Test func runPreviewProtectsSecretsAndDaemonFailureOffersRecovery() async throws {
        try await scene.until { store.selected?.name == "app-web" }
        scene.frame.setFrameOrigin(NSPoint(x: -20000, y: -20000))
        scene.frame.orderFrontRegardless()
        store.sampleRun = true
        store.present(.run, image: "acme/app:2.4.1")
        try await scene.until {
            guard let sheet = scene.frame.attachedSheet, let preview = AX.find("run-preview", in: sheet) else { return false }
            return AX.value(preview).contains("--env-file") && sheet.frame.contains(AX.frame(preview))
        }
        let sheet = try #require(scene.frame.attachedSheet)
        let preview = try #require(AX.find("run-preview", in: sheet))
        #expect(!AX.value(preview).contains("production"), "Do not display environment values in the preview")
        #expect(sheet.frame.width == CGFloat(scene.settings.theme.metrics.sheetWidth))
        store.sheet = nil
        try await scene.until { scene.frame.attachedSheet == nil }

        store.present(.pull, image: "-x")
        store.startPull("-x")
        try await scene.until { AX.find("pull-image-error", in: scene.frame.attachedSheet) != nil }
        #expect(!AX.texts(in: try #require(scene.frame.attachedSheet)).contains(L("ui-container-image-hint")))
        store.sheet = nil
        try await scene.until { scene.frame.attachedSheet == nil }

        #expect(scene.fixture.app.mockContainers(connection: store.snapshot.connection, status: .daemonDown))
        store.retry()
        try await scene.until { AX.texts(in: scene.frame).contains("sudo systemctl start docker") }
        let texts = AX.texts(in: scene.frame)
        #expect(texts.contains(L("ui-container-down")), "The daemon failure replaces the closed preview")
        #expect(texts.contains { $0.contains("docker.service") && $0.contains("inactive") })
    }

    @Test func terminalHeaderShowsTheImageWithoutGuessingTheShell() async throws {
        try await scene.until { store.selected != nil }
        let item = try #require(store.selected)
        let job = try #require(store.enter(item.id))
        try #require(await store.finishEntry(job, sessions: scene.stores.sessions))
        scene.fixture.model.page = .terminal
        try await scene.until { store.snapshot.status == .idle && AX.texts(in: scene.frame).contains(item.name) }
        #expect(AX.texts(in: scene.frame).contains(item.image))
    }

    @Test func logsStayOpenWhenMaximizedAndSearchReopensTheRightHost() async throws {
        let stores = scene.stores
        let app = scene.fixture.model
        let window = scene.window
        try await scene.until { !store.logs.lines.isEmpty }
        let connection = store.snapshot.connection
        window.maximized.insert("containers")
        try await scene.until { AX.find("container-logs", in: scene.frame) != nil && AX.find("container-tab-images", in: scene.frame) == nil }
        #expect(!store.logs.lines.isEmpty)
        window.maximized.remove("containers")
        store.console = .environment
        try await scene.until { store.logs.id.isEmpty }
        store.toggleEnv("NODE_ENV")
        app.page = .overview
        try await scene.until { store.snapshot.status == .idle }
        #expect(store.revealed.isEmpty)
        let search = window.hostSearch
        search.update("worker", hosts: stores.hosts)
        let hit = try #require(search.results.first { $0.kind == .container })
        #expect(HostSearch.group(hit) == "ui-nav-containers")
        await search.open(hit, from: search.generation, lock: app.lockGeneration, window: window, app: app, hosts: stores.hosts,
                          editor: stores.editor, settings: scene.settings, files: stores.files, sessions: stores.sessions, containers: store)
        try await scene.until { store.selected?.name == "app-worker" && store.logs.id == store.selection }
        #expect(store.snapshot.connection == connection)
        #expect(stores.sessions.snapshot.tabs.isEmpty)
    }

    @Test func choosingAContainerOfAFoldedGroupScrollsToIt() async throws {
        try await scene.until { store.selected?.name == "app-web" }
        for n in 0..<30 {
            let spec = RunSpec(image: "busybox", name: "extra-\(n)", ports: [], env: [], mounts: [], restart: "no")
            store.present(.run)
            _ = try await store.run(spec, enter: false).finish()
            store.sheet = nil
        }
        try await scene.until { store.selected?.name == "extra-29" }
        let first = try #require(store.rows.first { $0.name == "app-web" }).id
        let hidden = try #require(store.rows.first { $0.name == "extra-28" }).id
        func row(_ id: String) -> NSRect? { AX.frame("container-row-\(id)", in: scene.frame) }
        func shown(_ id: String) -> Bool {
            guard let row = row(id) else { return false }
            return scene.hosting.testDescendants.contains {
                guard let scroll = $0 as? NSScrollView else { return false }
                let area = scene.frame.convertToScreen(scroll.convert(scroll.bounds, to: nil))
                return area.minX <= row.minX && area.maxX >= row.maxX && area.minY <= row.minY + 1 && area.maxY >= row.maxY - 1
            }
        }
        store.select(first)
        func group() -> NSObject? { AX.all(in: scene.frame).first { AX.name($0).hasPrefix(L("ui-container-standalone")) } }
        try await scene.until { shown(first) && group() != nil }
        AX.press(try #require(group()))
        try await scene.until { group().map(AX.value) == L("ui-group-expand") && row(hidden) == nil }
        scene.frame.setContentSize(NSSize(width: 1440, height: 260))
        let above = try #require(store.rows.first { $0.name == "app-worker" }).id
        store.select(above)
        try await scene.until { shown(above) && !shown(first) }
        store.select(hidden)
        try await scene.until { shown(hidden) }
        try await Task.sleep(for: .milliseconds(400))
        scene.commitFrame()
        #expect(shown(hidden))
        scene.frame.setContentSize(NSSize(width: 1440, height: 900))
        try await scene.until {
            scene.hosting.testDescendants.compactMap { $0 as? NSScrollView }.forEach { $0.contentView.scroll(to: .zero) }
            return group() != nil
        }
        AX.press(try #require(group()))
        try await scene.until { group().map(AX.value) == L("ui-group-expand") && row(hidden) == nil }
        store.show(try #require(store.host), id: hidden)
        try await scene.until { shown(hidden) }
    }

    @Test static func layerStatusAndSizes() {
        var layer = PullLayer(id: "abc", status: "Waiting", current: nil, total: nil)
        #expect(layer.descriptionText == L("ui-container-layer-wait") && layer.fraction == 0)
        layer.status = "Downloading"
        layer.current = 1024
        layer.total = 4096
        #expect(layer.fraction == 0.25 && layer.descriptionText == L("ui-container-layer-download") + " · 1.0 KB / 4.0 KB")
        layer.status = "Pull complete"
        #expect(layer.complete && layer.fraction == 1 && layer.descriptionText == L("ui-container-layer-done") + " · 4.0 KB")
    }

    @Test static func logTimeRequiresACompleteTimestampAndWhitespace() {
        for (prefix, expected) in [("01:23:45 ", "01:23:45"), ("99:00:07\t  ", "99:00:07"), ("１２:３４:５６\u{a0}", "１２:３４:５６")] {
            #expect(ContainerDisplay.logTime(prefix[...]) == expected[...])
        }
        for prefix in ["", "1:23:45 ", "01:23:45", "01:23:456 ", "01:23:4x ", "01-23:45 ", "01:23.45 ", "01:23:45  extra ", " 01:23:45 "] {
            #expect(ContainerDisplay.logTime(prefix[...]) == nil)
        }
    }
}
