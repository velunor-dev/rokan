// SwiftUI draws a fade as the opacity of every layer inside, so entering content shows as many translucent layers that
// are opaque at rest. Accessibility frames do not follow the entrance. Scrollers and disabled icons stay translucent and
// account for the few layers that may differ.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct ContentEntranceTests {
    private static func translucent(_ layer: CALayer) -> Int {
        (layer.opacity < 1 ? 1 : 0) + (layer.sublayers ?? []).reduce(0) { $0 + translucent($1) }
    }

    private func check(_ s: ShellScene, enters: Bool, change: () -> Void) async throws {
        let layer = try #require(s.hosting.layer)
        s.commitFrame()
        var pace = Pace()
        pace.tick()
        change()
        var most = 0
        for _ in 0..<30 {
            s.commitFrame()
            pace.tick()
            most = max(most, Self.translucent(layer))
            try await Task.sleep(for: .milliseconds(20))
        }
        s.commitFrame()
        #expect(enters && pace.stalled || (most > Self.translucent(layer) + 12) == enters)
    }

    @Test(arguments: [true, false]) func theOverviewModes(focused: Bool) async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        if !focused { s.window.watchMotion(of: s.frame) }
        for mode in [OverviewMode.matrix, .topology, .list] {
            try await check(s, enters: focused) { s.settings.setOverviewMode(mode) }
        }
    }

    @Test func theContainerTabs() async throws {
        let s = try await ShellScene.make(page: .containers)
        defer { s.close() }
        let store = s.stores.containers
        try await s.until { store.snapshot.status == .ready }
        try await check(s, enters: true) { store.changeTab(.images) }
    }

    @Test func theManageSections() async throws {
        let s = try await ShellScene.make(page: .manage, scenario: .management)
        defer { s.close() }
        let store = s.stores.manage
        s.stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        store.watch(Fixture.Showcase.hosts[0])
        try await s.fixture.waitUntil(seconds: 8) { store.snapshot.status == .available }
        try await check(s, enters: true) { store.section = .logs }
    }

    @Test func theSettingsCategories() async throws {
        let s = try await ShellScene.make()
        defer { s.close() }
        try await check(s, enters: false) { s.fixture.model.page = .settings }
        for category in [SettingsPage.Category.terminal, .keys, .appearance] {
            try await check(s, enters: true) { s.window.settingsCategory = category }
        }
    }
}
