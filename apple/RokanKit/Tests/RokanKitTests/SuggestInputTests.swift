import AppKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct SuggestInputTests {
    @Test(arguments: [[], ["Vultr", "Hetzner"]])
    func aSuggestionFillsTheField(suggestions: [String]) async throws {
        let entry = Entry()
        let s = try await StoreScene.make()
        defer { s.close() }
        s.show(Observed {
            SuggestInput(label: "Vendor", text: entry.binding, suggestions: suggestions, suggestionsLabel: "Used before", identifier: "vendor") {
                entry.commits += 1
            }.frame(width: 300)
        }.frame(width: 600, height: 400))
        try await s.type("AWS", into: "vendor")
        try await s.until { entry.text == "AWS" }
        #expect((s.element("vendor-suggestions") != nil) == !suggestions.isEmpty)
        guard !suggestions.isEmpty else { return }
        try await s.press("vendor-suggestions")
        try await s.press("vendor-suggestion-1")
        try await s.until { entry.text == "Hetzner" && s.field("vendor")?.stringValue == "Hetzner" && s.element("vendor-suggestion-1") == nil }
    }
}
