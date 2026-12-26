// Interface text comes from the Rust Fluent bundles through label(id:). Labels mirrors the Rust current language so
// SwiftUI and withObservationTracking re-render when it changes; Bridge.flush and AppModel.start call sync(). L reads
// the language first to register that dependency and never caches the text; with arguments it renders through
// labelArgs (named text arguments). Sizes, percentages, dates and clock times come from the Rust formatters
// (bytes, fileBytes, percent, displayDate, dayTime, relativeTime).
import Foundation
import Observation
import RokanCore

@MainActor @Observable public final class Labels {
    public static let shared = Labels()

    public private(set) var language = currentLanguage()

    public var locale: Locale { Locale(identifier: language) }

    private init() {}

    public func sync() {
        let current = currentLanguage()
        if current != language { language = current }
    }
}

@MainActor public func L(_ id: String) -> String {
    _ = Labels.shared.language
    return label(id: id)
}

@MainActor public func L(_ id: String, _ args: [String: String]) -> String {
    _ = Labels.shared.language
    return labelArgs(id: id, args: args)
}
