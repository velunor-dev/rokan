// A form field with several numbered lines, for text short enough to be copied on each change.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct NumberedText: NSViewRepresentable {
    @Binding var text: String
    var editable = true
    var line: UInt32?
    let label: String
    let theme: Theme

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = OverlayScrollView()
        scroll.hasVerticalScroller = true
        let editor = NumberedTextView()
        editor.isEditable = editable
        scroll.documentView = editor
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let editor = scroll.documentView as? NumberedTextView else { return }
        scroll.styleOverlayScrollers(theme)
        editor.setAccessibilityLabel(label)
        editor.font = theme.font(.mono)
        editor.numberFont = theme.font(.numericSmall)
        editor.textContainerInset = NSSize(width: CGFloat(theme.metrics.h44), height: theme.spacing(1))
        editor.backgroundColor = NSColor(theme.color(.field))
        editor.textColor = NSColor(theme.color(.text))
        if editor.string != text && !editor.hasMarkedText() { editor.string = text }
        editor.change = { [unowned editor] in text = editor.string }
        editor.highlighted = line.map(Int.init)
        editor.needsDisplay = true
    }
}
