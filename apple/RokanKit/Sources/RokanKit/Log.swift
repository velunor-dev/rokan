// Install diagnostics before creating the Rust App. Never fall back to the host path.
// Mock processes own one temporary directory. Exit handlers also cover probes that call exit
// directly, but cannot run after a forced kill. Never log user input or rendered errors.
import Foundation
import RokanCore

public struct Log {
    let directory: URL
    private let mode: String
    private var temporary = false

    public static func host(home: String, development: Bool) -> Log {
        Log(directory: URL(filePath: logDefaultDir(home: home, development: development)), mode: "host")
    }

    #if canImport(RokanMock)
    public static func isolated(_ root: URL) -> Log {
        Log(directory: root.appending(path: "Logs"), mode: "isolated")
    }

    public static func mock(_ scenario: String) -> Log {
        Log(directory: URL.temporaryDirectory.appending(path: "Rokan-\(UUID().uuidString)"), mode: "mock scenario=\(scenario)", temporary: true)
    }
    #endif

    public func install() {
        let files = FileManager.default
        if temporary {
            do {
                try files.createDirectory(at: directory, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
            } catch { return }
            atexit_b { [directory] in try? FileManager.default.removeItem(at: directory) }
        } else if (try? files.destinationOfSymbolicLink(atPath: directory.path)) != nil {
            return
        }
        let bundle = Bundle.main
        let version = bundle.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "unknown"
        let build = bundle.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "unknown"
        let os = ProcessInfo.processInfo.operatingSystemVersion
        #if arch(arm64)
        let arch = "arm64"
        #else
        let arch = "x86_64"
        #endif
        let banner = "version=\(version) build=\(build) macOS=\(os.majorVersion).\(os.minorVersion).\(os.patchVersion) arch=\(arch) language=\(AppModel.systemLanguage) mode=\(mode)"
        try? logInstall(dir: directory.path, banner: banner)
    }

    public static func error(_ target: String, _ message: String) { logWrite(level: .error, target: target, message: message) }
    public static func warn(_ target: String, _ message: String) { logWrite(level: .warn, target: target, message: message) }
    public static func info(_ target: String, _ message: String) { logWrite(level: .info, target: target, message: message) }
    public static func debug(_ target: String, _ message: String) { logWrite(level: .debug, target: target, message: message) }
}
