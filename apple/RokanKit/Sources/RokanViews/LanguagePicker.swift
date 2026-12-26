// Language selection and shared settings write status. Reserve "system" for the system choice and preserve
// saved tags even without a translation. Welcome shows the effective language without writing a preference.
//
// PickStatus belongs to the caller across remounts. Only the latest pick may finish its write or publish its
// error. Use fail for an error that must surface even if a newer pick has started.
import RokanCore
import RokanKit
import SwiftUI

struct LanguageItem: Hashable, Sendable {
    let tag: String
    let title: String
}

struct LanguagePicker: View {
    let status: PickStatus
    var system = true
    @Environment(SettingsStore.self) private var settings

    static func languageItems(_ snapshot: SettingsSnapshot, system: Bool, current: String) -> (items: [LanguageItem], selected: String) {
        var items = system ? [LanguageItem(tag: "system", title: L("ui-language-system"))] : []
        items += snapshot.languages.map { LanguageItem(tag: $0.tag, title: $0.name) }
        guard case .tag(let tag) = snapshot.language else { return (items, system ? "system" : current) }
        if !snapshot.languages.contains(where: { $0.tag == tag }) { items.append(LanguageItem(tag: tag, title: tag)) }
        return (items, tag)
    }

    var body: some View {
        let theme = settings.theme
        let (items, selected) = Self.languageItems(settings.snapshot, system: system, current: Labels.shared.language)
        let choices = items.map { Choice(value: $0.tag, title: $0.title, identifier: "language-\($0.tag)") }
        let pick: @MainActor (String) -> Void = { tag in
            status.run(pending: tag) { try await settings.setLanguage(tag == "system" ? .system : .tag(tag: tag)) }
        }
        HStack(spacing: theme.spacing(2)) {
            Dropdown(titleID: "ui-language", identifier: "language", choices: choices, selected: status.value(selected), pick: pick)
            if let error = status.error {
                ErrorText(text: error)
            }
        }
    }
}

@MainActor @Observable final class PickStatus {
    @ObservationIgnored private var latest = 0
    private(set) var error: String?
    private(set) var isWriting = false

    private var pending: Any?

    func value<T>(_ current: T) -> T { pending as? T ?? current }

    func start() -> Int {
        pending = nil
        isWriting = false
        latest += 1
        error = nil
        return latest
    }

    func finish(_ pick: Int, error: String?) {
        guard pick == latest else { return }
        pending = nil
        isWriting = false
        self.error = error
    }

    func clear() { error = nil }

    func fail(_ error: String) {
        self.error = error
    }

    @discardableResult func run(pending value: Any? = nil, _ work: @escaping @MainActor () async throws -> Void) -> Task<Void, Never> {
        let pick = start()
        pending = value
        isWriting = true
        return Task {
            var failure: String?
            do {
                try await work()
            } catch {
                failure = error.message
            }
            finish(pick, error: failure)
        }
    }
}

extension Array where Element: Equatable {
    func neighbour(of element: Element, moving direction: MoveCommandDirection, vertical: Bool = false) -> Element? {
        let forward: Bool
        switch (direction, vertical) {
        case (.left, false), (.up, true): forward = false
        case (.right, false), (.down, true): forward = true
        default: return nil
        }
        guard let index = firstIndex(of: element) else { return forward ? first : last }
        let next = forward ? index + 1 : index - 1
        return indices.contains(next) ? self[next] : nil
    }
}
