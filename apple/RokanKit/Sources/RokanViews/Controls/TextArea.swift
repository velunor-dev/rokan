// A field of several lines that keeps its height and scrolls. Tab leaves it as it leaves a field of one line, so the key
// has to be taken from the editor, which would write it, and the window asked for the next view.
import AppKit
import RokanKit
import SwiftUI

struct TextArea: View {
    let label: String
    @Binding var text: String
    let identifier: String
    let lines: Int
    var mono = false
    var invalid = false
    var hint = ""
    var commit: @MainActor () -> Void = {}
    @Environment(SettingsStore.self) private var settings
    @FocusState private var focused: Bool
    @State private var place = NSView()

    var body: some View {
        let theme = settings.theme
        let font = theme.font(mono ? .mono : .body)
        let line = CGFloat(theme.metrics.h20)
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        TextEditor(text: $text)
            .font(Font(font)).scrollContentBackground(.hidden)
            .autocorrectionDisabled()
            .lineSpacing(line - ceil(font.ascender - font.descender + font.leading))
            .frame(height: line * CGFloat(lines))
            .focused($focused)
            .onKeyPress(keys: [.tab], phases: .down) { press in
                press.modifiers.contains(.shift) ? place.window?.selectPreviousKeyView(nil) : place.window?.selectNextKeyView(nil)
                return .handled
            }
            .onChange(of: focused) { if !focused { commit() } }
            .padding(theme.spacing(1))
            .background(theme.color(.field), in: shape)
            .background(Place(view: place).accessibilityHidden(true))
            .overlay {
                if invalid { shape.strokeBorder(theme.color(.statusAlert), lineWidth: CGFloat(theme.metrics.separator)).allowsHitTesting(false) }
            }
            .focusRing(focused, theme: theme, radius: CGFloat(theme.metrics.radius))
            .accessibilityLabel(label).accessibilityHint(hint).accessibilityIdentifier(identifier)
    }

    private struct Place: NSViewRepresentable {
        let view: NSView

        func makeNSView(context: Context) -> NSView { view }
        func updateNSView(_ view: NSView, context: Context) {}
    }
}
