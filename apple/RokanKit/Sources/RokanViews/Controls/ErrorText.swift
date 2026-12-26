// Inline failure text. Preserve the supplied message verbatim.
import RokanKit
import SwiftUI

struct ErrorText: View {
    let text: String
    var role: TextRole = .body
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        Text(verbatim: text)
            .font(Font(settings.theme.font(role)))
            .foregroundStyle(settings.theme.color(.statusAlert))
    }
}
