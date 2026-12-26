// Mixed groups use two native bindings so VoiceOver also announces the mixed state.
import RokanKit
import SwiftUI

struct Checkbox: View {
    @Binding var isOn: Bool
    let label: String
    let identifier: String
    var note: String?
    var enabled = true
    var alert = false
    var mixed: Bool?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let title = VStack(alignment: .leading, spacing: theme.spacing(0)) {
            Text(label)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(alert ? .textAlert : enabled ? .text : .textTertiary))
            if let note {
                Text(note).font(Font(theme.font(.small))).foregroundStyle(theme.color(alert ? .textAlert : .textTertiary))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        Group {
            if let mixed {
                let sources = [Binding { isOn || mixed } set: { isOn = $0 }, Binding { isOn && !mixed } set: { isOn = $0 }]
                Toggle(sources: sources, isOn: \.self) { title }
            } else {
                Toggle(isOn: $isOn) { title }
            }
        }
        .toggleStyle(RokanCheckbox())
        .disabled(!enabled)
        .accessibilityIdentifier(identifier)
    }
}
