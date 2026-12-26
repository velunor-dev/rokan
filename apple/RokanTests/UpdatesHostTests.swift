// Hosted tests of updater eligibility, relaunch confirmation and cycle errors.
// Keep the Debug feed and public key empty so the app cannot start live update checks. The scheduled checks run Sparkle
// against a bundle and a loopback feed made for the test.
@testable import Rokan
import AppKit
import Network
import os
import RokanCore
import RokanKit
@testable import RokanViews
import Sparkle
import Testing

@MainActor @Suite(.serialized) struct UpdatesHostTests {
    @Test func debugNeverStartsTheUpdater() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        #expect(Bundle.main.object(forInfoDictionaryKey: "SUFeedURL") as? String == "")
        #expect(Bundle.main.object(forInfoDictionaryKey: "SUPublicEDKey") as? String == "")
        let updates = Updates(bundle: .main, gate: QuitGate(tray: TrayStore(tray: fixture.app.tray(), bridge: Bridge()), confirmer: AnsweringConfirmer(false)))
        #expect(updates.state == .unsupported(reasonID: "ui-update-off"))
        updates.check()
        #expect(updates.state == .unsupported(reasonID: "ui-update-off"))
    }

    @Test func translocatedOrReadOnlyIsStuck() {
        #expect(Updates.stuck(URL(filePath: "/private/var/folders/x/AppTranslocation/0A1B/d/Rokan.app")))
        #expect(Updates.stuck(URL(filePath: "/System/Applications/Calculator.app")))
        #expect(!Updates.stuck(FileManager.default.temporaryDirectory))
    }

    @Test func aCancelledRelaunchAsksAgainAndRelaunches() async throws {
        let (fixture, stores) = try await Fixture.stores(Fixture.populated)
        defer { fixture.model.shutdown() }
        stores.sessions.openLocal()
        let confirmer = AnsweringConfirmer(false)
        let gate = QuitGate(tray: stores.tray, confirmer: confirmer)
        let updates = Updates(bundle: .main, gate: gate)
        var installs = 0
        #expect(updates.updater(Self.updater, shouldPostponeRelaunchForUpdate: .empty(), untilInvokingBlock: { installs += 1 }))
        try await fixture.waitUntil { confirmer.asked.count == 1 && !gate.pending }
        #expect(installs == 0)
        confirmer.answer = true
        updates.installAndRelaunch()
        try await fixture.waitUntil { installs == 1 }
        let message = L("ui-update-relaunch-busy", ["transfers": "0", "local": "1"])
        #expect(confirmer.asked.map(\.message) == [message, message])
        #expect(confirmer.asked.allSatisfy { $0.identifier == "update-relaunch" })
    }

    @Test func aCycleFailingAfterTheDownloadIsFailed() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        defer { fixture.model.shutdown() }
        let updates = Updates(bundle: .main, gate: QuitGate(tray: TrayStore(tray: fixture.app.tray(), bridge: Bridge()), confirmer: AnsweringConfirmer(false)))
        let error = NSError(domain: SUSparkleErrorDomain, code: Int(SUError.signatureError.rawValue), userInfo: [NSLocalizedDescriptionKey: "bad signature"])
        updates.updater(Self.updater, willDownloadUpdate: .empty(), with: NSMutableURLRequest(url: URL(filePath: "/")))
        updates.updater(Self.updater, didFinishUpdateCycleFor: .updatesInBackground, error: error)
        #expect(updates.state == .failed(reason: "bad signature"))
        #expect(updates.updater(Self.updater, willInstallUpdateOnQuit: .empty(), immediateInstallationBlock: {}))
        #expect(updates.state.stage == .ready)
        updates.updater(Self.updater, didFinishUpdateCycleFor: .updatesInBackground, error: error)
        #expect(updates.state == .failed(reason: "bad signature"))
    }

    @Test func scheduledChecksLightTheButtonAndKeepFindingNewerVersions() async throws {
        let fixture = try await Fixture.make(Fixture.populated)
        let domain = "dev.rokan.Rokan.updates-test"
        let root = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        defer {
            fixture.model.shutdown()
            UserDefaults.standard.removePersistentDomain(forName: domain)
            try? FileManager.default.removeItem(at: root)
        }
        let contents = root.appending(path: "Test.app/Contents")
        try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
        let feed = try await Feed()
        defer { feed.listener.cancel() }
        let info: [String: Any] = [
            "CFBundleIdentifier": domain, "CFBundleName": "Test", "CFBundlePackageType": "APPL", "CFBundleVersion": "1",
            "CFBundleShortVersionString": "0.0.1", "SUFeedURL": "http://127.0.0.1:\(feed.port)/appcast.xml", "SUEnableAutomaticChecks": false,
            "SUPublicEDKey": Data(repeating: 7, count: 32).base64EncodedString(),
        ]
        try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: contents.appending(path: "Info.plist"))
        func publish(_ version: String) {
            let item = """
            <item><sparkle:version>\(version)</sparkle:version><sparkle:shortVersionString>\(version)</sparkle:shortVersionString>
            <enclosure url="https://127.0.0.1/\(version).zip" length="1" type="application/octet-stream" sparkle:edSignature="\(Data(count: 64).base64EncodedString())"/></item>
            """
            let xml = """
            <?xml version="1.0"?><rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
            <channel>\(item)</channel></rss>
            """
            feed.xml.withLock { $0 = xml }
        }
        let bundle = try #require(Bundle(url: root.appending(path: "Test.app")))
        let updates = Updates(bundle: bundle, gate: QuitGate(tray: TrayStore(tray: fixture.app.tray(), bridge: Bridge()), confirmer: AnsweringConfirmer(false)))
        let updater = try #require(updates.updater)
        let windows = NSApp.windows.count
        for (version, state) in [
            ("2.0", UpdateState.available(version: "2.0")), ("3.0", .available(version: "3.0")), ("1", .upToDate),
        ] {
            publish(version)
            updater.checkForUpdatesInBackground()
            try await fixture.waitUntil { updates.state == state && !updater.sessionInProgress }
            #expect(updates.newer == state.version)
            #expect(NSApp.windows.count == windows, "a scheduled check opened a window")
        }
    }

    @Test func aReadyUpdateInstallsOnceFromEitherButton() throws {
        _ = Keeper.window
        let driver = UpdateDriver(hostBundle: .main, delegate: nil)
        defer { driver.dismissUpdateInstallation() }
        var install: (() -> Void)?
        var replies: [SPUUserUpdateChoice] = []
        driver.onReady = { install = $0 }
        driver.showReady { replies.append($0) }
        #expect(replies.isEmpty)
        let press = try #require(install)
        press()
        press()
        #expect(replies == [.install])
    }

    @Test func extractingIsStillDownloading() async throws {
        let (fixture, updates) = try await Self.idle()
        defer { fixture.model.shutdown() }
        updates.updater(Self.updater, willDownloadUpdate: .empty(), with: NSMutableURLRequest(url: URL(filePath: "/")))
        updates.updater(Self.updater, willExtractUpdate: .empty())
        #expect(updates.state.stage == .downloading(percent: nil))
        (updates as any SPUUpdaterDelegate).updater?(Self.updater, didExtractUpdate: .empty())
        #expect(updates.state.stage == .downloading(percent: nil) && !updates.state.actionable)
    }

    @Test func aFailedOrCancelledCheckKeepsTheKnownVersion() async throws {
        let (fixture, updates) = try await Self.idle()
        defer { fixture.model.shutdown() }
        updates.updater(Self.updater, didFindValidUpdate: .empty())
        let version = try #require(updates.newer)
        let offline = NSError(domain: SUSparkleErrorDomain, code: Int(SUError.downloadError.rawValue), userInfo: [NSLocalizedDescriptionKey: "offline"])
        updates.updater(Self.updater, didFinishUpdateCycleFor: .updates, error: offline)
        #expect(updates.state == .failed(reason: "offline") && updates.newer == version)
        updates.sample(.checking, newer: version)
        updates.updater(Self.updater, didFinishUpdateCycleFor: .updates, error: nil)
        #expect(updates.state == .available(version: version))
        updates.updaterDidNotFindUpdate(Self.updater)
        #expect(updates.newer == nil)
    }

    private final class Feed: Sendable {
        let listener: NWListener
        let xml = OSAllocatedUnfairLock(initialState: "")
        var port: UInt16 { listener.port!.rawValue }

        init() async throws {
            let parameters = NWParameters.tcp
            parameters.requiredInterfaceType = .loopback
            listener = try NWListener(using: parameters)
            listener.newConnectionHandler = { [xml] connection in
                connection.start(queue: .global())
                connection.receive(minimumIncompleteLength: 1, maximumLength: 65536) { _, _, _, _ in
                    let body = xml.withLock { $0 }
                    let head = "HTTP/1.1 200 OK\r\nContent-Type: application/xml\r\nContent-Length: \(body.utf8.count)\r\nConnection: close\r\n\r\n"
                    connection.send(content: Data((head + body).utf8), completion: .contentProcessed { _ in connection.cancel() })
                }
            }
            await withCheckedContinuation { ready in
                let once = OSAllocatedUnfairLock(initialState: false)
                listener.stateUpdateHandler = { state in
                    if state == .ready, once.withLock({ defer { $0 = true }; return !$0 }) { ready.resume() }
                }
                listener.start(queue: .global())
            }
        }
    }

    private static func idle() async throws -> (Fixture, Updates) {
        let fixture = try await Fixture.make(Fixture.populated)
        let gate = QuitGate(tray: TrayStore(tray: fixture.app.tray(), bridge: Bridge()), confirmer: AnsweringConfirmer(false))
        return (fixture, Updates(bundle: .main, gate: gate))
    }

    private static var updater: SPUUpdater {
        SPUUpdater(hostBundle: .main, applicationBundle: .main, userDriver: SPUStandardUserDriver(hostBundle: .main, delegate: nil), delegate: nil)
    }
}
