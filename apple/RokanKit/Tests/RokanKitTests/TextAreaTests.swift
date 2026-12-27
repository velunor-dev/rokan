import AppKit
import Carbon.HIToolbox
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct TextAreaTests {
    @Test func linesScrollInAFixedHeightAndTabLeaves() async throws {
        let entry = Entry("one")
        let s = try await StoreScene.make()
        defer { s.close() }
        s.show(Observed {
            VStack {
                TextArea(label: "Names", text: entry.binding, identifier: "names", lines: 3, mono: true) { entry.commits += 1 }
                TextInput(label: "Next", text: .constant(""), identifier: "next")
            }.frame(width: 300)
        }.frame(width: 600, height: 400))
        let editor = { s.hosting.testDescendants.lazy.compactMap { $0 as? NSTextView }.first { !$0.isFieldEditor } }
        try await s.until { editor() != nil && s.element("names") != nil }
        let view = try #require(editor())
        let scroll = try #require(view.enclosingScrollView)
        let height = scroll.frame.height
        #expect(s.frame.makeFirstResponder(view))
        view.insertText(String(repeating: "\nname", count: 20), replacementRange: NSRange(location: 3, length: 0))
        try await s.until { entry.text.split(separator: "\n").count == 21 }
        try await s.until { view.frame.height > scroll.contentSize.height }
        #expect(scroll.frame.height == height)
        try s.key(9, kVK_Tab)
        try await s.until { s.frame.firstResponder !== view && entry.commits == 1 }
        #expect(!entry.text.contains("\t"))
        #expect((s.frame.firstResponder as? NSTextView)?.isFieldEditor == true)
    }
}
