// Isolate the process logger and language in child tests with temporary roots.
// Exercise the real export with a path double, never a system save panel.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct LogTests {
    @Test func destinations() {
        let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
        #expect(Log.host(home: root.path, development: false).directory.path == root.appending(path: "Library/Logs/Rokan").path)
        #expect(Log.host(home: root.path, development: true).directory.path == root.appending(path: "Library/Logs/Rokan Dev").path)
        #expect(Log.isolated(root).directory.path == root.appending(path: "Logs").path)
        let mock = Log.mock("showcase").directory
        #expect(mock.deletingLastPathComponent().path == URL.temporaryDirectory.path)
        #expect(mock != Log.mock("showcase").directory)
    }

    @Test func mockCleanup() async throws {
        let result = try await #require(processExitsWith: .success, observing: [\.standardOutputContent]) {
            let log = Log.mock("showcase")
            log.install()
            let path = try #require(logDir())
            #expect(FileManager.default.fileExists(atPath: path))
            FileHandle.standardOutput.write(Data(path.utf8))
        }
        let path = String(decoding: result.standardOutputContent, as: UTF8.self)
        #expect(path.hasPrefix(URL.temporaryDirectory.path))
        #expect(!FileManager.default.fileExists(atPath: path))
    }

    @Test func isolatedBannerAndLevels() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
            defer { try? FileManager.default.removeItem(at: root) }
            Log.isolated(root).install()
            #expect(logDir() == root.appending(path: "Logs").path)
            let f = try await Fixture.make(Fixture.populated)
            defer { f.model.shutdown() }
            Log.debug("ui.test", "disabled")
            f.model.verboseLogging = true
            Log.debug("ui.test", "enabled")
            Log.info("ui.test", "opened")
            Log.warn("ui.test", "retry")
            Log.error("ui.test", "failed")
            let out = root.appending(path: "export.log")
            try await f.model.exportLog(path: out.path, redact: false)
            let text = try String(contentsOf: out, encoding: .utf8)
            for field in ["version=", "build=", "macOS=", "arch=", "language=", "mode=isolated"] {
                #expect(text.contains(field))
            }
            #expect(!text.contains("ui.test disabled"))
            for message in ["DEBUG ui.test enabled", "INFO  ui.test opened", "WARN  ui.test retry", "ERROR ui.test failed"] {
                #expect(text.contains(message))
            }
        }
    }

    @Test func isolatedLogsDoNotFollowLinks() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let root = URL.temporaryDirectory.appending(path: UUID().uuidString)
            let other = root.appending(path: "other")
            let files = FileManager.default
            try files.createDirectory(at: other, withIntermediateDirectories: true)
            defer { try? files.removeItem(at: root) }
            try files.createSymbolicLink(at: root.appending(path: "Logs"), withDestinationURL: other)
            Log.isolated(root).install()
            #expect(logDir() == nil)
            #expect(try files.contentsOfDirectory(atPath: other.path).isEmpty)
        }
    }

    @Test func searchAndUnavailableActions() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let f = try await Fixture.make(Fixture.populated, locale: "zh_CN")
            defer { f.model.shutdown() }
            for word in ["诊断", "日志", "导出"] {
                #expect(SettingsSearch.matches(word, shortcuts: [], account: false, updates: false).contains { $0.category == .general && $0.anchor == "ui-log-title" })
            }
            let host = TestStatusHost()
            defer { host.close() }
            host.window.setContentSize(NSSize(width: 800, height: 600))
            host.present(NSHostingView(rootView: GeneralSection(rows: SettingsRows())
                .environment(f.model).environment(f.model.settings)))
            for id in ["log-verbose", "log-export", "log-reveal"] {
                let button = try #require(host.element(id))
                #expect(!AX.enabled(button))
            }
        }
    }

    @Test func verboseMarkerAndNavigation() async {
        await #expect(processExitsWith: .success) { @MainActor in
            Log.mock("populated").install()
            let (f, stores) = try await Fixture.stores(Fixture.populated)
            defer { f.model.shutdown() }
            let window = WindowState()
            let host = TestStatusHost()
            defer { host.close() }
            host.window.setContentSize(NSSize(width: 1200, height: 600))
            host.present(NSHostingView(rootView: VStack {
                GeneralSection(rows: SettingsRows())
                StatusBar(version: "")
            }.environment(f.model).environment(f.model.settings).environment(window)
                .environment(stores.sessions).environment(stores.hosts).environment(stores.forwards).environment(stores.transfers)))
            for id in ["log-verbose", "log-export", "log-reveal"] {
                let button = try #require(host.element(id))
                #expect(AX.enabled(button))
            }
            #expect(!logVerbose())
            #expect(host.element("log-marker") == nil)
            try host.press("log-verbose")
            try await f.waitUntil { logVerbose() && host.element("log-marker") != nil }
            let marker = try #require(host.element("log-marker"))
            #expect(AX.name(marker) == L("ui-log-active"))
            window.settingsCategory = .terminal
            try host.press("log-marker")
            try await f.waitUntil { f.model.page == .settings && window.settingsCategory == .general }
            try host.press("log-verbose")
            try await f.waitUntil { !logVerbose() && host.element("log-marker") == nil }
        }
    }

    @Test func exportSelectionAndFailure() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let log = Log.mock("populated")
            log.install()
            #expect(logDir() == log.directory.path)
            let f = try await Fixture.make(Fixture.populated)
            defer { f.model.shutdown() }
            let out = log.directory.appending(path: "export.log")
            let paths = PathDouble(out.path)
            let status = PickStatus()
            let setting = LogSetting(app: f.model, paths: paths, status: status)
            Log.info("ui.window", "host=\"example.invalid\"")
            await setting.export().value
            #expect(status.error == nil)
            let name = try #require(paths.asked.first?.name)
            #expect(name.wholeMatch(of: /Rokan-diagnostic-[0-9]{8}-[0-9]{4}\.log/) != nil)
            let redacted = try String(contentsOf: out, encoding: .utf8)
            #expect(!redacted.contains("example.invalid"))
            #expect(redacted.contains("mock") && redacted.contains("populated"))
            paths.redact = false
            await setting.export().value
            #expect(try String(contentsOf: out, encoding: .utf8).contains("example.invalid"))
            paths.answer = nil
            await setting.export().value
            #expect(status.error == nil)
            paths.answer = log.directory.appending(path: "rokan.log").path
            await setting.export().value
            #expect(try !#require(status.error).isEmpty)
            #expect(status.error?.contains(L("ui-log-export-failed")) == false)
            paths.answer = out.path
            await setting.export().value
            let text = try String(contentsOf: out, encoding: .utf8)
            #expect(text.contains("log-export-failed"))
            #expect(!text.contains("Could not export the diagnostic log"))
        }
    }
}
