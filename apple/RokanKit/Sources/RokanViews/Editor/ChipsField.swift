// Connection tag entry. Leave Return and Backspace with the input method during composition. Only consume
// backward deletion when the caller actually handles it.
import AppKit
import RokanKit
import SwiftUI

struct ChipsField: View {
    let tags: [String]
    let text: String
    let change: @MainActor (String) -> Void
    let submit: @MainActor () -> Void
    let deleteBackward: @MainActor () -> Bool
    let remove: @MainActor (Int) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            if !tags.isEmpty {
                Flow(spacing: theme.spacing(1)) {
                    ForEach(Array(tags.enumerated()), id: \.offset) { index, tag in
                        RemovableChip(title: tag, identifier: "editor-tag-\(index)") { remove(index) }
                    }
                }
            }
            CommandField(text: text, placeholder: L("ui-editor-tags"), identifier: "editor-tags", onEndEditing: submit, change: change) { selector in
                switch selector {
                case #selector(NSResponder.insertNewline(_:)):
                    submit()
                    return true
                case #selector(NSResponder.deleteBackward(_:)):
                    return deleteBackward()
                default:
                    return false
                }
            }
        }
    }
}
