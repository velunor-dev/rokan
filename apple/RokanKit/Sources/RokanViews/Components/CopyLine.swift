// Monospaced text to take elsewhere, with its copy button below. A button that has the focus as its dialog opens shows no
// ring for it unless a key opened the dialog, and shows one when the focus comes back.
import RokanKit
import SwiftUI

struct CopyLine: View {
    let value: String
    let title: String
    let identifier: String
    var note = ""
    var fill = ThemeColorName.field
    var focusOnAppear = false
    let copy: () -> Void
    @Environment(SettingsStore.self) private var settings
    @FocusState private var focused: Bool
    @State private var quiet = false

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .trailing, spacing: theme.spacing(1)) {
            Text(verbatim: value)
                .font(Font(theme.font(.mono))).textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(theme.spacing(2)).frame(maxWidth: .infinity, alignment: .leading)
                .background(theme.color(fill), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
            HStack(spacing: theme.spacing(2)) {
                if !note.isEmpty {
                    Text(note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                Button(action: copy) { Label(L(title), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                    .accessibilityIdentifier(identifier)
                    .focusable(interactions: focusOnAppear ? .edit : .activate)
                    .focused($focused)
                    .environment(\.quietFocus, quiet)
                    .onChange(of: focused) { if !focused { quiet = false } }
                    .initialDialogFocus {
                        guard focusOnAppear else { return }
                        quiet = !MenuPointer.keyed
                        focused = true
                    }
            }
        }
    }
}
