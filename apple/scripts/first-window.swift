// Measures time to the first visible app window for release-measure.sh. On success print "<ms> <pid>"
// and own the process until the caller closes stdin. Use metadata only so the measurement needs neither
// window titles nor contents and can run without Screen Recording permission.
import AppKit

func fail(_ message: String, _ process: Process?) -> Never {
    process?.terminate()
    FileHandle.standardError.write(Data("first-window: \(message)\n".utf8))
    exit(1)
}

let arguments = Array(CommandLine.arguments.dropFirst())
guard let executable = arguments.first else { fail("usage: first-window.swift <executable> [arguments...]", nil) }
let process = Process()
process.executableURL = URL(fileURLWithPath: executable)
process.arguments = Array(arguments.dropFirst())
let exited = DispatchSemaphore(value: 0)
process.terminationHandler = { _ in exited.signal() }
process.standardInput = FileHandle.nullDevice
process.standardOutput = FileHandle.nullDevice
process.standardError = FileHandle.nullDevice
let start = DispatchTime.now().uptimeNanoseconds
do {
    try process.run()
} catch {
    fail("cannot start \(executable): \(error.localizedDescription)", nil)
}
let pid = process.processIdentifier
while true {
    let elapsed = DispatchTime.now().uptimeNanoseconds - start
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as? [[CFString: Any]] ?? []
    let shown = windows.contains { window in
        guard window[kCGWindowOwnerPID] as? Int32 == pid, window[kCGWindowLayer] as? Int == 0,
              let bounds = window[kCGWindowBounds] as? [String: Double], let alpha = window[kCGWindowAlpha] as? Double
        else { return false }
        return alpha > 0 && bounds["Width"] ?? 0 > 0 && bounds["Height"] ?? 0 > 0
    }
    if shown {
        FileHandle.standardOutput.write(Data("\(elapsed / 1_000_000) \(pid)\n".utf8))
        _ = readLine()
        guard process.isRunning else { fail("\(executable) exited during measurement", nil) }
        process.terminate()
        guard exited.wait(timeout: .now() + 10) == .success else { fail("process \(pid) did not exit", nil) }
        exit(0)
    }
    if !process.isRunning { fail("\(executable) exited before it showed a window", nil) }
    if elapsed > 10_000_000_000 { fail("\(executable) showed no window within 10 s", process) }
    usleep(2000)
}
