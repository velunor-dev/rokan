// Selects the backend and diagnostics before AppDelegate constructs an App. XCTest takes precedence.
// In mock builds, RokanUpdateTestRecord forces the first-run mock because Sparkle relaunches without arguments.
// Reject invalid diagnostic values before opening real data. Shots require a matching page and mock scenario.
// Foreground idle probes honor the launch lease from perf.sh so cancelled launches cannot start late.
// Isolated runs use the real backend with a memory keystore. Require a fresh data path because the keystore
// cannot recover an earlier root key. Reject symlinks at the root, home and home/.ssh to avoid following them
// into unrelated data or SSH configuration.
import Foundation
#if ROKAN_MOCK
import RokanCore
#endif

enum Launch {
    case host, test
    #if ROKAN_MOCK
    case mock(MockScenario, probe: Probe.Mode?, prompt: MockPrompt?)
    case isolated(URL)
    #endif

    #if ROKAN_MOCK
    static let development = true
    #else
    static let development = false
    #endif

    struct Invalid: Error, Equatable {
        let message: String
    }

    static func parse(
        _ arguments: [String], environment: [String: String], info: [String: Any] = Bundle.main.infoDictionary ?? [:]
    ) throws(Invalid) -> Launch {
        if environment["XCTestConfigurationFilePath"] != nil { return .test }
        #if ROKAN_MOCK
        if info[Updates.testRecord] != nil { return .mock(.firstRun, probe: nil, prompt: nil) }
        if let index = arguments.firstIndex(of: "-RokanShot") {
            let values = arguments.dropFirst(index + 1)
            guard arguments.filter({ $0 == "-RokanShot" }).count == 1,
                  arguments.filter({ $0 == "-RokanMock" }).count == 1,
                  !["-RokanSmoke", "-RokanPerf", "-RokanMockPrompt", "-RokanIsolated"].contains(where: arguments.contains),
                  let mock = value("-RokanMock", in: arguments),
                  let rawPage = values.first, let page = ShotPage(rawValue: rawPage),
                  let path = values.dropFirst().first, path.hasPrefix("/") else {
                throw Invalid(message: "-RokanShot needs one -RokanMock, a known page and an absolute path without other diagnostics")
            }
            let scenario = try Self.scenario(mock)
            guard mock == page.scenario else {
                throw Invalid(message: "-RokanShot page does not match the mock scenario")
            }
            return .mock(scenario, probe: .shot(page: page, path: path), prompt: nil)
        }
        let probe = try probe(arguments)
        let prompt = try prompt(arguments)
        let isolated = try isolated(arguments)
        if let scenario = value("-RokanMock", in: arguments) {
            let scenario = try Self.scenario(scenario)
            if probe == .pinnedIdle, scenario != .showcase || prompt != nil ||
                arguments.filter({ $0 == "-RokanPerf" }).count != 1 || arguments.filter({ $0 == "-RokanMock" }).count != 1 {
                throw Invalid(message: "pinned-idle needs one -RokanPerf and one -RokanMock showcase without a prompt")
            }
            if let probe, [.terminalIdle, .pinnedIdle, .monitorIdle, .monitorUnfocused, .processesIdle,
                           .terminalMemory, .historyDefault, .historyMax].contains(probe),
               let lease = environment["ROKAN_PERF_FRONT"], !FileManager.default.fileExists(atPath: lease) {
                throw Invalid(message: "Foreground probe launch was cancelled")
            }
            return .mock(scenario, probe: probe, prompt: prompt)
        }
        if let flag = ["-RokanSmoke", "-RokanPerf", "-RokanMockPrompt"].first(where: arguments.contains) {
            throw Invalid(message: "\(flag) needs -RokanMock <scenario>")
        }
        if let isolated { return .isolated(isolated) }
        #endif
        return .host
    }

    #if ROKAN_MOCK
    private static func value(_ flag: String, in arguments: [String]) -> String? {
        arguments.firstIndex(of: flag).map { arguments.dropFirst($0 + 1).first ?? "" }
    }

    private static func isolated(_ arguments: [String]) throws(Invalid) -> URL? {
        guard let path = value("-RokanIsolated", in: arguments) else { return nil }
        if arguments.contains("-RokanMock") { throw Invalid(message: "-RokanIsolated cannot be combined with -RokanMock") }
        guard path.hasPrefix("/") else { throw Invalid(message: "-RokanIsolated needs an absolute path") }
        let root = URL(fileURLWithPath: path)
        let type = { (url: URL) in (try? FileManager.default.attributesOfItem(atPath: url.path))?[.type] as? FileAttributeType }
        guard type(root) == .typeDirectory else {
            throw Invalid(message: "-RokanIsolated needs an existing directory that is not a symbolic link: \(path)")
        }
        if type(root.appendingPathComponent("data")) != nil {
            throw Invalid(message: "-RokanIsolated directory already holds data: \(path)")
        }
        let home = root.appendingPathComponent("home")
        for url in [home, home.appendingPathComponent(".ssh")] where type(url) == .typeSymbolicLink {
            throw Invalid(message: "-RokanIsolated home must not be a symbolic link: \(url.path)")
        }
        return root
    }

    private static func scenario(_ value: String) throws(Invalid) -> MockScenario {
        switch value {
        case "first-run": return .firstRun
        case "welcome-empty": return .populated(connections: 0, groups: 0)
        case "populated": return .populated(connections: 3, groups: 1)
        case "root-missing": return .rootMissing
        case "root-missing-recoverable": return .rootMissingRecoverable
        case "locked": return .locked
        case "keystore-denied": return .keyStoreDenied
        case "keystore-unavailable": return .keyStoreUnavailable
        case "keystore-waiting": return .keyStoreWaiting
        case "user-themes": return .userThemes
        case "themes-unreadable": return .themesUnreadable
        case "showcase": return .showcase
        case "management": return .management
        case "overview": return .overview
        case "large": return .populated(connections: 5000, groups: 200)
        case "one-group": return .populated(connections: 5000, groups: 1)
        default: throw Invalid(message: "unknown -RokanMock scenario: \(value)")
        }
    }

    private static func prompt(_ arguments: [String]) throws(Invalid) -> MockPrompt? {
        switch value("-RokanMockPrompt", in: arguments) {
        case nil: return nil
        case "password": return .password
        case "keyboard": return .keyboard
        case "host-key": return .hostKey
        case let prompt?: throw Invalid(message: "unknown -RokanMockPrompt value: \(prompt)")
        }
    }

    private static func probe(_ arguments: [String]) throws(Invalid) -> Probe.Mode? {
        switch value("-RokanSmoke", in: arguments) {
        case nil: break
        case "1": return .smoke
        case let flag?: throw Invalid(message: "unknown -RokanSmoke value: \(flag)")
        }
        switch value("-RokanPerf", in: arguments) {
        case nil: return nil
        case "idle": return .idle
        case "transitions": return .transitions
        case "spinner": return .spinner
        case "terminal-grid": return .terminalGrid
        case "terminal-full": return .terminalFull
        case "keystroke": return .keystroke
        case "terminal-memory": return .terminalMemory
        case "history-default": return .historyDefault
        case "history-max": return .historyMax
        case "terminal-idle": return .terminalIdle
        case "monitor-idle": return .monitorIdle
        case "monitor-unfocused": return .monitorUnfocused
        case "processes-idle": return .processesIdle
        case "hosts-scroll": return .hostsScroll
        case "hosts-filter": return .hostsFilter
        case "hosts-push": return .hostsPush
        case "hosts-usage": return .hostsUsage
        case "overview-idle": return .overviewIdle
        case "pinned-idle": return .pinnedIdle
        case "group-hosts": return .groupHosts
        case let mode?: throw Invalid(message: "unknown -RokanPerf mode: \(mode)")
        }
    }
    #endif
}
