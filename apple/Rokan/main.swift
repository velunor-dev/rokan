// App entry: AppKit's NSApplication runs directly (no SwiftUI App lifecycle); pages are SwiftUI hosted in AppKit
// windows. The delegate is kept alive for the whole run because NSApplication holds it weakly.
// The language of the app goes in front of the system's languages for this run only (the argument domain is never
// saved). macOS picks the glyphs of Chinese, Japanese and Korean text, its own panels and Sparkle's window by that list
// and reads it once, when NSApplication starts and the first text is drawn: a language chosen later shows there after
// the next launch. The list macOS gave stays in AppModel.systemLanguage.
import AppKit
import RokanCore
import RokanKit

MainActor.assumeIsolated {
    var home: String?
    if case .host = try? Launch.parse(CommandLine.arguments, environment: ProcessInfo.processInfo.environment) { home = NSHomeDirectory() }
    let language = launchLanguage(home: home, development: Launch.development, locale: AppModel.systemLanguage)
    var arguments = UserDefaults.standard.volatileDomain(forName: UserDefaults.argumentDomain)
    arguments["AppleLanguages"] = [language] + Locale.preferredLanguages
    UserDefaults.standard.setVolatileDomain(arguments, forName: UserDefaults.argumentDomain)
    let app = RokanApplication.shared
    let delegate = AppDelegate()
    app.delegate = delegate
    app.setActivationPolicy(.regular)
    withExtendedLifetime(delegate) { app.run() }
}
