// Adapts Sparkle's update cycle to the About page, menu and QuitGate. Leave update windows to Sparkle.
// Require a feed and public key before starting. Sparkle cannot replace a translocated or read-only app.
// Use statfs because volumeIsReadOnly can miss the sealed system volume.
// Ready means a click installs at once: Sparkle handed over the install block of an automatic download, or waits in its
// own Install and Relaunch window, whose reply may be given only once, by either button. Until then extracting and preparing count as downloading; Sparkle ignores a click there.
// A cycle can still fail once ready. Sparkle's own UI can change automatic downloads during a cycle. Release notes follow
// system language preferences, independent of Rokan's.
// Sparkle asks to postpone only once per update. After cancellation, retry through QuitGate with the held
// relaunch handler. Calling the install handler directly would bypass confirmation. Both expire with the cycle.
// In mock builds RokanUpdateTestRecord enables unattended updates for scripts/tests/update-e2e.sh. Append
// "launched <version> <state>", "ready <version>" and "cycle <code> <reason>" (zero for success) to that file.
// A scheduled check that finds an update lights the top bar's button instead of opening Sparkle's window. Sparkle's own
// gentle reminder would hold the session open until answered, and no later version would be found meanwhile, so
// UpdateDriver answers «dismiss» right away: the schedule goes on, and the button starts a check of its own, whose window
// opens as usual. Sparkle has no such answer once an update is prepared to install on quit, or was downloaded but needs
// authorization: a version released after it is found only when that one is installed or skipped, or Rokan restarts.
import AppKit
import Observation
import RokanCore
import RokanKit
import RokanViews
import Sparkle

@MainActor @Observable final class Updates: NSObject, UpdateChecking, SPUUpdaterDelegate, @MainActor SPUStandardUserDriverDelegate {
    private(set) var state: UpdateState
    private(set) var newNotes: String?
    private(set) var newer: String?
    var automaticDownloads = false {
        didSet {
            guard let updater, updater.automaticallyDownloadsUpdates != automaticDownloads else { return }
            updater.automaticallyDownloadsUpdates = automaticDownloads
        }
    }
    @ObservationIgnored private let gate: QuitGate
    @ObservationIgnored private(set) var updater: SPUUpdater?
    @ObservationIgnored private var install: (() -> Void)?
    @ObservationIgnored private var relaunch: (() -> Void)?
    #if ROKAN_MOCK
    nonisolated static let testRecord = "RokanUpdateTestRecord"
    @ObservationIgnored private var record: URL?
    #endif

    init(bundle: Bundle, gate: QuitGate) {
        self.gate = gate
        let configured = ["SUFeedURL", "SUPublicEDKey"].allSatisfy { (bundle.object(forInfoDictionaryKey: $0) as? String)?.isEmpty == false }
        state = !configured ? .unsupported(reasonID: "ui-update-off")
            : Self.stuck(bundle.bundleURL) ? .unsupported(reasonID: "ui-update-move") : .idle
        super.init()
        #if ROKAN_MOCK
        record = (bundle.object(forInfoDictionaryKey: Self.testRecord) as? String).map { URL(fileURLWithPath: $0) }
        note("launched \(bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "") \(state)")
        #endif
        guard state == .idle else { return }
        let driver = UpdateDriver(hostBundle: bundle, delegate: self)
        driver.onReady = { [weak self] install in
            guard let self, let newer else { return }
            self.install = install
            state = .ready(version: newer)
        }
        let updater = SPUUpdater(hostBundle: bundle, applicationBundle: bundle, userDriver: driver, delegate: self)
        updater.updateCheckInterval = TimeInterval(updateInterval())
        do {
            try updater.start()
        } catch {
            Log.error("ui.update", "updater did not start code=\((error as NSError).code)")
            state = .unsupported(reasonID: "ui-update-off")
            return
        }
        self.updater = updater
        automaticDownloads = updater.automaticallyDownloadsUpdates
        #if ROKAN_MOCK
        if record != nil { updater.checkForUpdatesInBackground() }
        #endif
    }

    var supportsGentleScheduledUpdateReminders: Bool { true }

    #if ROKAN_MOCK
    func sample(_ state: UpdateState, newer: String? = nil) {
        self.newer = newer ?? state.version
        self.state = state
    }

    private func note(_ line: String) {
        guard let record, let handle = try? FileHandle(forWritingTo: record) else { return }
        _ = try? handle.seekToEnd()
        try? handle.write(contentsOf: Data("\(line)\n".utf8))
        try? handle.close()
    }
    #endif

    static func stuck(_ app: URL) -> Bool {
        var volume = statfs()
        return app.path.contains("/AppTranslocation/") || statfs(app.path, &volume) == 0 && volume.f_flags & UInt32(MNT_RDONLY) != 0
    }

    func check() {
        guard let updater else { return }
        switch state {
        case .idle, .upToDate, .failed: state = .checking
        default: break
        }
        updater.checkForUpdates()
    }

    func installAndRelaunch() {
        if let relaunch {
            if !gate.relaunch(install: { relaunch() }) { relaunch() }
        } else if let install {
            install()
        } else {
            updater?.checkForUpdates()
        }
    }

    @objc func choose(_ sender: NSMenuItem) {
        if case .ready = state { installAndRelaunch() } else { check() }
    }

    func updater(_ updater: SPUUpdater, didFindValidUpdate item: SUAppcastItem) {
        Log.info("ui.update", "update available")
        newNotes = item.itemDescription
        newer = item.displayVersionString
        state = .available(version: item.displayVersionString)
    }

    func updaterDidNotFindUpdate(_ updater: SPUUpdater) {
        Log.info("ui.update", "up to date")
        newer = nil
        state = .upToDate
    }

    func updater(_ updater: SPUUpdater, willDownloadUpdate item: SUAppcastItem, with request: NSMutableURLRequest) {
        state = .downloading(version: item.displayVersionString)
    }

    func userDidCancelDownload(_ updater: SPUUpdater) {
        if case .downloading(let version) = state { state = .available(version: version) }
    }

    func updater(_ updater: SPUUpdater, willExtractUpdate item: SUAppcastItem) {
        state = .downloading(version: item.displayVersionString)
    }

    func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem, immediateInstallationBlock: @escaping () -> Void) -> Bool {
        install = immediateInstallationBlock
        newNotes = item.itemDescription
        state = .ready(version: item.displayVersionString)
        #if ROKAN_MOCK
        if record != nil {
            note("ready \(item.versionString)")
            installAndRelaunch()
        }
        #endif
        return true
    }

    func updater(_ updater: SPUUpdater, userDidMake choice: SPUUserUpdateChoice, forUpdate item: SUAppcastItem, state: SPUUserUpdateState) {
        guard choice == .skip else { return }
        newNotes = nil
        newer = nil
        self.state = .idle
    }

    func updater(_ updater: SPUUpdater, shouldPostponeRelaunchForUpdate item: SUAppcastItem, untilInvokingBlock installHandler: @escaping () -> Void) -> Bool {
        relaunch = installHandler
        return gate.relaunch { installHandler() }
    }

    func updater(_ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck, error: (any Error)?) {
        automaticDownloads = updater.automaticallyDownloadsUpdates
        install = nil
        relaunch = nil
        let error = error as NSError?
        #if ROKAN_MOCK
        note("cycle \(error?.code ?? 0) \(error?.localizedDescription ?? "")")
        #endif
        if let error, !(error.domain == SUSparkleErrorDomain && error.code == Int(SUError.noUpdateError.rawValue)) {
            switch (updateCheck, state) {
            case (.updates, _), (_, .downloading), (_, .ready):
                Log.error("ui.update", "update failed code=\(error.code)")
                state = .failed(reason: error.localizedDescription)
                return
            default:
                Log.warn("ui.update", "background check failed code=\(error.code)")
            }
        }
        if state == .checking { state = newer.map { .available(version: $0) } ?? .idle }
    }
}

final class UpdateDriver: SPUStandardUserDriver {
    var onReady: (@escaping () -> Void) -> Void = { _ in }

    override func showUpdateFound(with item: SUAppcastItem, state: SPUUserUpdateState, reply: @escaping (SPUUserUpdateChoice) -> Void) {
        if state.userInitiated { super.showUpdateFound(with: item, state: state, reply: reply) } else { reply(.dismiss) }
    }

    override func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        var pending: ((SPUUserUpdateChoice) -> Void)? = reply
        let answer = { (choice: SPUUserUpdateChoice) in
            pending?(choice)
            pending = nil
        }
        super.showReady(toInstallAndRelaunch: answer)
        onReady { answer(.install) }
    }
}

extension Updates: NSMenuItemValidation {
    func validateMenuItem(_ item: NSMenuItem) -> Bool {
        state.actionable
    }
}
