// A text field with a menu of texts used before. Any other text can be typed; without suggestions there is no menu.
import RokanKit
import SwiftUI

struct SuggestInput: View {
    let label: String
    @Binding var text: String
    let suggestions: [String]
    let suggestionsLabel: String
    let identifier: String
    var error: String?
    var placeholder = ""
    var commit: @MainActor () -> Void = {}
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        TextInput(label: label, text: $text, identifier: identifier, error: error, placeholder: placeholder,
                  accessory: suggestions.isEmpty ? nil : AnyView(menu), commit: commit)
    }

    private var menu: some View {
        let metrics = settings.theme.metrics
        return RokanMenu(title: suggestionsLabel) {
            for (index, suggestion) in suggestions.enumerated() {
                MenuEntry.choice(title: suggestion, checked: suggestion == text, identifier: "\(identifier)-suggestion-\(index)") {
                    text = suggestion
                    commit()
                }
            }
        } label: {
            Image(icon: .caretDown).glyph(CGFloat(metrics.iconSmall))
                .foregroundStyle(settings.theme.color(.textSecondary))
                .frame(width: CGFloat(metrics.h24), height: CGFloat(metrics.h24))
        }
        .accessibilityLabel(suggestionsLabel)
        .accessibilityIdentifier("\(identifier)-suggestions")
    }
}
