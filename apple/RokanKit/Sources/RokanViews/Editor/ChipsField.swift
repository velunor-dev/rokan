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
                        chip(tag, index: index)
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

    private func chip(_ tag: String, index: Int) -> some View {
        let theme = settings.theme
        return HStack(spacing: 0) {
            Text(tag)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.text))
                .lineLimit(1)
                .padding(.leading, theme.spacing(1))
            Button { remove(index) } label: {
                Image(icon: .x)
                    .glyph(theme.spacing(1))
                    .foregroundStyle(theme.color(.textTertiary))
                    .frame(width: CGFloat(theme.metrics.h20), height: CGFloat(theme.metrics.h24))
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(L("ui-remove-named", ["name": tag]))
            .accessibilityIdentifier("editor-tag-\(index)-remove")
        }
        .overlay(Capsule().strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator)).allowsHitTesting(false))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("editor-tag-\(index)")
    }
}
