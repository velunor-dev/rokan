// Tests file panel navigation, drafts and action availability. The mock cannot race a locate against a
// new revision, so simulate the pending lookup with selected IDs but no resolved rows.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor final class FilesPanelTests {
    private let fixture: Fixture
    private let stores: Stores
    private var files: FilesStore { stores.files }

    init() async throws { (fixture, stores) = try await Fixture.stores(.showcase) }
    isolated deinit { fixture.model.shutdown() }

    private let window = WindowState()
    private var model: FilesPanelModel { window.files }
    private var status: PickStatus { window.filesStatus }

    private func opened(_ index: Int) async throws -> String {
        try await fixture.opened(stores, host: Fixture.Showcase.hosts[index]).session
    }

    private func tab(_ session: String) throws -> String {
        try #require(stores.sessions.snapshot.tabs.first { $0.leaves.contains(session) }).id
    }

    @Test static func breadcrumbsKeepParentLeafAndAbsolutePaths() {
        let parts = FilesToolbar.levels("/a/b/c/d")
        #expect(FilesToolbar.ancestors(parts) == ["/a", "/a/b"])
        #expect(FilesToolbar.ancestors(FilesToolbar.levels("/a/b")).isEmpty && FilesToolbar.ancestors(["/"]).isEmpty)
        #expect(FilesToolbar.levels("/") == ["/"])
        #expect(FilesToolbar.levels("/var/www/app logs/") == ["/", "/var", "/var/www", "/var/www/app logs"])
    }

    @Test(arguments: [("/", "/"), ("/C:", "C:\\"), ("/C:/Users/li", "C:\\Users\\li"), ("/1:/a", "/1:/a"), ("/C:a", "/C:a"), ("", "")])
    static func windowsPathsAreShownWithDrives(path: String, shown: String) {
        #expect(FilesToolbar.shown(path, windows: true) == shown)
        #expect(FilesToolbar.shown(path, windows: false) == path)
    }

    @Test func listingRetriesAndFollowsFilterVisibility() async throws {
        let body = { [files] in FilesPanelModel.body(files.snapshot, session: files.session) }
        #expect(body() == .note(L("ui-files-no-session")))
        let session = stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await fixture.waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected && stores.files.session == session
        }
        #expect(body() == .loading)
        fixture.app.mockFailNext(call: MockCall.filesList)
        await files.open(session: session)
        try await fixture.waitUntil { files.snapshot.status == .failed }
        let error = try #require(files.snapshot.error)
        #expect(!error.isEmpty && body() == .failed(error))
        #expect(FilesPanelModel.canRefresh(files.snapshot) && !FilesPanelModel.canUp(files.snapshot))
        await files.open(session: session)
        try await fixture.waitUntil { files.snapshot.status == .ready }
        #expect(body() == .rows(note: nil))
        model.editPath("/home/mock/releases/41", store: files)
        await model.commitPath(store: files, status: status)?()
        #expect(files.snapshot.path == "/home/mock/releases/41" && files.snapshot.total == 0 && body() == .rows(note: nil))
        #expect(await files.go(session: session, path: "/home/mock").message == nil)
        #expect(!model.filterShown(files.snapshot))
        model.toggleFilter(store: files, status: status)
        #expect(model.filterShown(files.snapshot) && model.filterFocusOnAppear)
        model.filterAppeared()
        #expect(!model.filterFocusOnAppear && model.filterShown(files.snapshot))
        files.setFilter(session: session, text: "zzz")
        #expect(files.snapshot.filter == "zzz")
        #expect(files.snapshot.shown == 0 && body() == .rows(note: nil), "Filtering to zero results")
        model.toggleFilter(store: files, status: status)
        #expect(files.snapshot.filter.isEmpty && !model.filterShown(files.snapshot))
        #expect(body() == .rows(note: nil), "Hiding the filter restores the listing")
        files.setFilter(session: session, text: "log")
        #expect(model.filterShown(files.snapshot))
        files.setFilter(session: session, text: "")
        fixture.app.mockFailNext(call: MockCall.filesList)
        model.editPath("logs", store: files)
        await model.commitPath(store: files, status: status)?()
        #expect(files.snapshot.path == "/home/mock" && files.snapshot.status == .ready)
        #expect(body() == .rows(note: nil))
        #expect(status.error?.isEmpty == false)
        #expect(model.pathDraft == "logs")
    }

    @Test static func anEmptyListingSaysSoBelowTheHeader() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let files = s.stores.files
        let session = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0]).session
        s.show(FilesPanel().environment(files).environment(s.stores.transfers))
        let below = { (id: String) in
            guard let note = AX.frame(id, in: s.frame), let table = AX.frame("files-table", in: s.frame) else { return false }
            let list = table.maxY - CGFloat(s.fixture.model.settings.theme.metrics.h28)
            return note.maxY <= list + 1 && note.midY < list && abs(note.midX - table.midX) < 1
        }
        files.setFilter(session: session, text: "zzz")
        try await s.until { below("files-no-match") }
        AX.press(try #require(s.element("files-clear-filter")))
        try await s.until { files.snapshot.filter.isEmpty && s.element("files-no-match") == nil }
        await files.go(session: session, path: "/home/mock/releases/41")
        try await s.until { below("files-empty") }
        #expect(s.fixture.app.mockDisconnect(session: session))
        try await s.until { s.element("files-rows-note") != nil && s.element("files-empty") == nil }
    }

    @Test(arguments: [false, true]) static func theFolderOfThePathTurnsWhileAnotherIsOpened(editing: Bool) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let files = s.stores.files
        let session = try await s.fixture.opened(s.stores, host: Fixture.Showcase.hosts[0]).session
        s.show(FilesToolbar().environment(files).environment(s.stores.transfers))
        try await s.until { s.element("files-level-/") != nil }
        if editing {
            s.window.files.editPath("/home", store: files)
            try await s.until { s.hosting.testDescendants.contains { ($0 as? NSTextField)?.isEditable == true } }
        }
        let turning = { AX.all(in: s.frame).contains { [AX.name($0), AX.value($0)].contains(L("ui-in-progress")) } }
        #expect(!turning())
        #expect(s.fixture.app.mockHold(call: MockCall.filesList))
        let going = Task { await files.go(session: session, path: "/home") }
        try await s.until { turning() }
        #expect(s.fixture.app.mockRelease(call: MockCall.filesList))
        _ = await going.value
        try await s.until { !turning() && files.snapshot.path == "/home" }
    }

    @Test static func aNarrowDockKeepsTheToolbarInsideAndEveryActionReachable() async throws {
        let s = try await ShellScene.make(page: .terminal)
        AX.enable(true)
        defer { AX.enable(false); s.close() }
        var layout = settled(stored: nil, panels: [PanelSlot(id: "hosts", dock: .trailing), PanelSlot(id: "files", dock: .leading)])
        layout.leading.active = "files"
        layout.leading.size = UInt32((s.settings.theme.metrics.dockMin / s.settings.theme.metrics.scale).rounded())
        try await s.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout)).get()
        let frames = { ["files-up", "files-follow", "files-more", "files-breadcrumbs"].map { AX.frame($0, in: s.frame) } }
        try await s.until {
            guard let dock = AX.frame("dock-leading", in: s.frame), dock.width < CGFloat(s.settings.theme.metrics.dockMin) + 8 else {
                return false
            }
            return frames().allSatisfy { $0.map { $0.minX >= dock.minX && $0.maxX <= dock.maxX && $0.width > 0 } == true }
        }
        let overflow = ["files-upload", "files-download", "files-new-folder", "files-refresh"]
        #expect(overflow.allSatisfy { AX.find($0, in: s.frame) == nil })
        AX.press(try #require(AX.find("files-more", in: s.frame)))
        try await s.until { (overflow + ["files-show-filter", "files-show-hidden"]).allSatisfy { AX.find($0, in: s.frame) != nil } }
        #expect(!s.stores.files.snapshot.showHidden)
        AX.press(try #require(AX.find("files-show-hidden", in: s.frame)))
        try await s.until { s.stores.files.snapshot.showHidden }
    }

    @Test func fileActionsDisableOfflineAndSettingsPersistAfterReconnect() async throws {
        let session = try await opened(0)
        let download = { [files] in FilesPanelModel.canDownload(files.snapshot, rows: files.selectedRows) }
        #expect(files.selection.isEmpty && !download())
        #expect(files.snapshot.actionable)
        files.select(ids: ["notes.txt"], at: try #require(files.place))
        #expect(download())
        #expect(FilesPanelModel.canGo(files.snapshot, session: files.session))
        #expect(FilesPanelModel.canUp(files.snapshot) && FilesPanelModel.canRefresh(files.snapshot))
        let visit = files.snapshot.visit
        #expect(fixture.app.mockDisconnect(session: session))
        try await fixture.waitUntil { files.snapshot.status == .offline }
        #expect(FilesPanelModel.body(files.snapshot, session: files.session) == .rows(note: L("ui-files-offline")))
        #expect(files.selection == ["notes.txt"] && !download())
        #expect(files.snapshot.shown == 7 && !files.snapshot.actionable)
        #expect(!FilesPanelModel.canGo(files.snapshot, session: files.session) && !FilesPanelModel.canUp(files.snapshot))
        #expect(!FilesPanelModel.canRefresh(files.snapshot))
        let place = try #require(files.place)
        for rows in [[], ["releases"], ["notes.txt"]] {
            let menu = files.menu(at: place, rows: rows)
            #expect(!menu.isEmpty && menu.filter(\.enabled).map(\.action) == (rows.isEmpty ? [] : [.copyPath]))
        }
        #expect(fixture.app.mockReconnected(session: session))
        try await fixture.waitUntil { files.snapshot.status == .ready && files.snapshot.actionable }
        #expect(files.snapshot.visit != visit)
        #expect(FilesPanelModel.body(files.snapshot, session: files.session) == .rows(note: nil))

        #expect(files.snapshot.follow)
        let saves = fixture.app.mockCalls(call: MockCall.saveSettings)
        let off = model.setFollow(false, store: files, status: status)
        #expect(!status.value(files.snapshot.follow))
        await off.value
        #expect(status.error == nil && !files.snapshot.follow)
        #expect(fixture.app.mockCalls(call: MockCall.saveSettings) > saves)
        let lists = fixture.app.mockCalls(call: MockCall.filesList)
        #expect(fixture.app.mockFeed(session: session, bytes: Data("\u{1b}]7;file://host/home/mock/logs\u{07}".utf8)))
        try await fixture.waitUntil { stores.sessions.focusedSession?.cwd == "/home/mock/logs" }
        #expect(fixture.app.mockCalls(call: MockCall.filesList) == lists)
        #expect(files.snapshot.path == "/home/mock")
        await model.setFollow(true, store: files, status: status).value
        #expect(files.snapshot.follow)
        try await fixture.waitUntil { files.snapshot.path == "/home/mock/logs" }
        #expect(fixture.app.mockCalls(call: MockCall.filesList) > lists)
        await model.up(store: files, status: status)?()
        #expect(status.error == nil && files.snapshot.path == "/home/mock")
        #expect(files.snapshot.shown == 7)
        await model.setShowHidden(true, store: files, status: status)
        #expect(status.error == nil && files.snapshot.showHidden && files.snapshot.shown == 9, "Show hidden after reconnect")
    }

    @Test(arguments: [true, false]) func aSilentSessionOffersTheIntegrationThatFollowingNeeds(accepts: Bool) async throws {
        _ = try await opened(0)
        await model.setFollow(false, store: files, status: status).value
        await model.toggleFollow(silent: true, store: files, status: status, confirmer: AnsweringConfirmer(accepts)).value
        #expect(status.error == nil && files.snapshot.follow == accepts)
        await model.toggleFollow(silent: true, store: files, status: status, confirmer: AnsweringConfirmer(accepts)).value
        #expect(status.error == (accepts ? L("ui-files-follow-silent") : nil) && files.snapshot.follow == accepts)
        await model.toggleFollow(silent: false, store: files, status: status, confirmer: AnsweringConfirmer(false)).value
        #expect(files.snapshot.follow != accepts)
    }

    @Test func thePathDraftBelongsToItsPlace() async throws {
        _ = try await opened(0)
        #expect(!window.focusFilesPath(files))
        model.pathVisible = true
        #expect(window.focusFilesPath(files))
        #expect(model.pathDraft == files.snapshot.path)
        model.editPath("logs", store: files)
        #expect(window.focusFilesPath(files))
        #expect(model.pathDraft == "logs")
        await model.commitPath(store: files, status: status)?()
        #expect(files.snapshot.path == "/home/mock/logs" && model.pathDraft == nil)
        #expect(status.error == nil)
        model.editPath("/nope", store: files)
        await model.commitPath(store: files, status: status)?()
        #expect(status.error?.isEmpty == false && model.pathDraft == "/nope")
        #expect(files.snapshot.path == "/home/mock/logs")
        model.cancelPath()
        #expect(model.pathDraft == nil)
        model.editPath("~", store: files)
        await model.commitPath(store: files, status: status)?()
        #expect(status.error == nil && files.snapshot.path == "/home/mock")
        #expect(model.pathDraft == nil)

        model.editPath("logs", store: files)
        let b = try await opened(1)
        model.sync(store: files)
        #expect(model.pathDraft == nil && model.commitPath(store: files, status: status) == nil)
        #expect(files.snapshot.path == "/home/mock")

        model.editPath("releases", store: files)
        model.sync(store: files)
        #expect(model.pathDraft == "releases")
        #expect(fixture.app.mockFeed(session: b, bytes: Data("\u{1b}]7;file://host/home/mock/logs\u{07}".utf8)))
        try await fixture.waitUntil { files.snapshot.path == "/home/mock/logs" }
        model.sync(store: files)
        #expect(model.pathDraft == nil)

        model.editPath("app.log", store: files)
        let visit = files.snapshot.visit
        #expect(fixture.app.mockDisconnect(session: b))
        try await fixture.waitUntil { files.snapshot.status == .offline }
        #expect(fixture.app.mockReconnected(session: b))
        try await fixture.waitUntil { files.snapshot.status == .ready && files.snapshot.actionable && files.snapshot.visit != visit }
        #expect(files.snapshot.path == "/home/mock/logs")
        model.sync(store: files)
        #expect(model.pathDraft == "app.log")
    }

    @Test func navigationTakesItsSessionAndDraftAtTheEvent() async throws {
        let a = try await opened(0)
        #expect(await files.go(session: a, path: "/home/mock/logs").message == nil)
        let up = try #require(model.up(store: files, status: status))
        let b = try await opened(1)
        await up()
        #expect(status.error == nil && files.files.state(session: a).path == "/home/mock")
        #expect(files.snapshot.path == "/home/mock")

        model.editPath("logs", store: files)
        let commit = try #require(model.commitPath(store: files, status: status))
        model.editPath("releases", store: files)
        stores.sessions.selectTab(tab: try tab(a))
        try await fixture.waitUntil { files.session == a }
        await commit()
        #expect(status.error == nil && files.files.state(session: b).path == "/home/mock/logs")
        #expect(files.snapshot.path == "/home/mock")
    }

    @Test func aDraftLeavesWithItsSessionEvenWhenTheSnapshotsAreEqual() async throws {
        let a = try await opened(0)
        let b = try await opened(1)
        #expect(files.files.state(session: a) == files.files.state(session: b))
        let panel = FilesPanel().environment(fixture.model.settings).environment(fixture.model).environment(window).environment(files)
            .environment(stores.sessions).environment(stores.transfers).environment(stores.documents)
        let hosting = NSHostingView(rootView: AnyView(panel))
        let frame = hosting.testWindow(width: 1200, height: 300)
        defer { frame.close() }
        hosting.layoutSubtreeIfNeeded()
        stores.sessions.selectTab(tab: try tab(a))
        try await fixture.waitUntil(laying: hosting) { files.session == a }
        model.editPath("logs", store: files)
        stores.sessions.selectTab(tab: try tab(b))
        try await fixture.waitUntil(laying: hosting) { files.session == b && model.pathDraft == nil }
        #expect(files.files.state(session: a) == files.snapshot)
    }
}
