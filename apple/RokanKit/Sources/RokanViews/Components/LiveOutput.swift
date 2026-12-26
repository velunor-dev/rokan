// Output that grows while it is read. The coordinator remembers what it shows as stream, first and last byte: within
// one stream it drops the front and appends the rest, any other stream replaces the text. The view follows the end
// until someone scrolls up and again once the end is reached. A size change is not a scroll, so it keeps following;
// AppKit moves the clip view once more after it, which the task corrects.
// When the front goes while someone reads further up, the line at the top and the selection stay where they are.
// Nothing is laid out before the view has a width, which would wrap every character.
import AppKit
import RokanKit
import SwiftUI

struct LiveOutput: NSViewRepresentable {
    let output: ManageStore.JobOutput
    let label: String
    let theme: Theme

    @MainActor final class Coordinator: NSObject {
        let scroll = OverlayScrollView()
        let view = NSTextView(usingTextLayoutManager: false)
        private var shown = ManageStore.JobOutput()
        private var notice = ""
        private var theme: Theme?
        private var follows = true
        private var updating = false
        private var resizing = false
        private var sizes: [NSSize] = []

        override init() {
            super.init()
            scroll.hasVerticalScroller = true
            scroll.drawsBackground = false
            scroll.documentView = view
            view.isEditable = false
            view.drawsBackground = false
            view.isVerticallyResizable = true
            view.autoresizingMask = [.width]
            view.textContainer?.widthTracksTextView = true
            view.textContainer?.lineFragmentPadding = 0
            scroll.contentView.postsBoundsChangedNotifications = true
            view.postsFrameChangedNotifications = true
            for (name, object) in [(NSView.boundsDidChangeNotification, scroll.contentView), (NSView.frameDidChangeNotification, view)] {
                NotificationCenter.default.addObserver(self, selector: #selector(moved), name: name, object: object)
            }
        }

        func show(_ output: ManageStore.JobOutput, label: String, theme: Theme) {
            view.setAccessibilityLabel(label)
            scroll.styleOverlayScrollers(theme)
            let notice = output.truncated ? L("ui-cert-truncated") + "\n" : ""
            let end = shown.first + UInt64(shown.bytes.count)
            let next = output.first + UInt64(output.bytes.count)
            let continues = theme == self.theme && output.stream == shown.stream && (shown.first...end).contains(output.first) && next >= end
            if continues && output.first == shown.first && next == end && notice == self.notice { return }
            guard let storage = view.textStorage else { return }
            let kept = continues ? Int(end - output.first) : 0
            let dropped = continues ? String(decoding: shown.bytes.dropLast(kept), as: UTF8.self).utf16.count : storage.length - self.notice.utf16.count
            let front = self.notice.utf16.count + dropped
            let shift = notice.utf16.count - front
            let selection = view.selectedRange()
            let top = continues && !follows && shift != 0 ? self.top() : nil

            updating = true
            storage.beginEditing()
            if dropped > 0 || notice != self.notice {
                storage.replaceCharacters(in: NSRange(location: 0, length: front), with: text(notice, .textTertiary, theme))
            }
            if next > end || !continues { storage.append(text(String(decoding: output.bytes.dropFirst(kept), as: UTF8.self), .textSecondary, theme)) }
            storage.endEditing()
            if theme != self.theme { view.textContainerInset = NSSize(width: theme.spacing(2), height: theme.spacing(1)) }
            (shown, self.notice, self.theme) = (output, notice, theme)

            let start = continues ? max(selection.location + shift, 0) : 0
            view.setSelectedRange(NSRange(location: start, length: continues ? max(NSMaxRange(selection) + shift - start, 0) : 0))
            if !continues { follows = true }
            updating = false
            if follows { scrollToEnd() } else if let top { scroll(to: (max(top.character + shift, 0), top.offset)) }
        }

        private func text(_ string: String, _ color: ThemeColorName, _ theme: Theme) -> NSAttributedString {
            let paragraph = NSMutableParagraphStyle()
            paragraph.minimumLineHeight = 18 * CGFloat(theme.metrics.scale)
            return NSAttributedString(string: string, attributes: [
                .font: NSFont.monospacedSystemFont(ofSize: theme.font(.small).pointSize, weight: .regular),
                .foregroundColor: theme.nsColor(color), .paragraphStyle: paragraph,
            ])
        }

        @objc private func moved() {
            guard !updating else { return }
            let sizes = [scroll.contentView.bounds.size, view.frame.size]
            if sizes != self.sizes {
                self.sizes = sizes
                guard follows else { return }
                scrollToEnd()
                resizing = true
                Task {
                    resizing = false
                    scrollToEnd()
                }
            } else if !resizing {
                follows = scroll.contentView.bounds.maxY >= view.frame.height - CGFloat(theme?.metrics.scale ?? 1) * 18
            }
        }

        private func scrollToEnd() {
            guard let layout = view.layoutManager, let container = view.textContainer, scroll.contentView.bounds.width > 0 else { return }
            updating = true
            layout.ensureLayout(for: container)
            view.scroll(NSPoint(x: 0, y: max(view.frame.height - scroll.contentView.bounds.height, 0)))
            sizes = [scroll.contentView.bounds.size, view.frame.size]
            updating = false
        }

        private func top() -> (character: Int, offset: CGFloat)? {
            guard let layout = view.layoutManager, let container = view.textContainer, layout.numberOfGlyphs > 0 else { return nil }
            let y = scroll.contentView.bounds.minY - view.textContainerOrigin.y
            var line = NSRange()
            let rect = layout.lineFragmentRect(forGlyphAt: layout.glyphIndex(for: NSPoint(x: 0, y: y), in: container), effectiveRange: &line)
            return (layout.characterIndexForGlyph(at: line.location), y - rect.minY)
        }

        private func scroll(to top: (character: Int, offset: CGFloat)) {
            guard let layout = view.layoutManager, let container = view.textContainer, let length = view.textStorage?.length, length > 0 else { return }
            updating = true
            layout.ensureLayout(for: container)
            let rect = layout.lineFragmentRect(forGlyphAt: layout.glyphIndexForCharacter(at: min(top.character, length - 1)), effectiveRange: nil)
            view.scroll(NSPoint(x: 0, y: rect.minY + top.offset + view.textContainerOrigin.y))
            sizes = [scroll.contentView.bounds.size, view.frame.size]
            updating = false
        }
    }

    func makeCoordinator() -> Coordinator { Coordinator() }
    func makeNSView(context: Context) -> NSScrollView { context.coordinator.scroll }
    func updateNSView(_ scroll: NSScrollView, context: Context) { context.coordinator.show(output, label: label, theme: theme) }
}
