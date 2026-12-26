// Localized settings index. Title IDs double as scroll anchors for SettingRow and SettingsGroup. Keys has its
// own layout, so route matches to its tab instead.
import RokanCore
import RokanKit

struct SettingsMatch: Hashable {
    let category: SettingsPage.Category
    let title: String
    let anchor: String?
}

@MainActor enum SettingsSearch {
    static func open(_ match: SettingsMatch, window: WindowState) -> String? {
        window.settingsCategory = match.category
        if match.category == .keys { window.keysTab = match.anchor == "ui-known-hosts" ? .knownHosts : .keys }
        return match.anchor
    }

    static func matches(_ query: String, shortcuts: [ShortcutAction], account: Bool, updates: Bool) -> [SettingsMatch] {
        settingsSearch(query: query, platform: .mac, actions: shortcuts, account: account, updates: updates).compactMap { hit in
            guard let category = SettingsPage.Category.allCases.first(where: { $0.identifier == hit.section }) else { return nil }
            return SettingsMatch(category: category, title: hit.title, anchor: hit.row)
        }
    }
}
