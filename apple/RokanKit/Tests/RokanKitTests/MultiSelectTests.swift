import AppKit
import Carbon.HIToolbox
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct MultiSelectTests {
    private func open(_ entry: Entry, long: String = "") async throws -> StoreScene {
        let s = try await StoreScene.make()
        let choices = ["a", "b", "c"].map { Choice(value: $0, title: $0 == "c" ? "Host \(long)\($0)" : "Host \($0)", identifier: "pick-\($0)") }
        s.show(Observed {
            MultiSelect(label: "Hosts", placeholder: "Choose", choices: choices, chosen: entry.chosen, identifier: "pick") { value, on in
                if on { entry.chosen.insert(value) } else { entry.chosen.remove(value) }
            }.frame(width: 300)
        }.frame(width: 600, height: 400))
        try await s.until { s.element("pick") != nil }
        return s
    }

    @Test func severalAreCheckedWhileTheMenuStaysOpen() async throws {
        let entry = Entry()
        let s = try await open(entry)
        defer { s.close() }
        try await s.press("pick")
        try await s.press("pick-a")
        try await s.until { s.element("pick-a-chip") != nil }
        #expect(s.element("pick-a").map(AX.value) == "✓")
        try s.key(NSDownArrowFunctionKey, kVK_DownArrow)
        try s.key(NSDownArrowFunctionKey, kVK_DownArrow)
        try await s.until { s.element("pick-b").map(AX.selected) == true }
        try s.key(32, kVK_Space)
        try await s.until { entry.chosen == ["a", "b"] && s.element("pick-b-chip") != nil }
        #expect(s.element("pick").map(AX.value) == "Host a, Host b")
        try s.key(32, kVK_Space)
        try await s.until { entry.chosen == ["a"] }
        #expect(s.element("pick-c") != nil)
        try s.key(27, kVK_Escape)
        try await s.until { s.element("pick-c") == nil }
        #expect(entry.chosen == ["a"])
    }

    @Test func aCutNameIsWholeInItsTooltip() async throws {
        let long = String(repeating: "production-", count: 12)
        let s = try await open(Entry(), long: long)
        defer { s.close() }
        try await s.press("pick")
        let tips = { s.hosting.testDescendants.compactMap { $0 as? MenuList.Row }.map { row in
            row.testDescendants.compactMap { ($0 as? TooltipTarget)?.text }
        } }
        try await s.until { tips() == [[], [], ["Host \(long)c"]] }
    }

    @Test func aChipIsRemovedAndTheRestOfTheFieldOpensTheMenu() async throws {
        let entry = Entry()
        entry.chosen = ["a", "b"]
        let s = try await open(entry)
        defer { s.close() }
        try s.click("pick-a-chip-remove")
        try await s.until { entry.chosen == ["b"] && s.element("pick-a-chip") == nil }
        #expect(s.element("pick-c") == nil)
        try s.click("pick")
        try await s.until { s.element("pick-c") != nil }
    }
}
