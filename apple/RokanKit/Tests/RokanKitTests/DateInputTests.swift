// The core names the days, so the steps are checked by their dates and hold in every language.
import AppKit
import Carbon.HIToolbox
import RokanCore
import RokanKit
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct DateInputTests {
    private func open(_ entry: Entry, error: String? = nil) async throws -> StoreScene {
        let s = try await StoreScene.make()
        s.show(Observed {
            DateInput(label: "Due", text: entry.binding, identifier: "due", error: error) { entry.commits += 1 }.frame(width: 200)
        }.frame(width: 600, height: 600).cancelsOnEscape { entry.closed += 1 })
        try await s.until { s.field("due") != nil }
        return s
    }

    private func month(_ s: StoreScene) -> String? { s.element("due-month").map { AX.name($0) + AX.value($0) } }

    private func selected(_ s: StoreScene) -> String? {
        AX.all(in: s.frame).first { AX.identifier($0)?.hasPrefix("due-2") == true && AX.selected($0) }.map(AX.name)
    }

    @Test func aDateIsTypedAndItsErrorShown() async throws {
        let entry = Entry()
        let s = try await open(entry, error: "No such day")
        defer { s.close() }
        #expect(s.field("due")?.placeholderAttributedString?.string ?? s.field("due")?.placeholderString == L("ui-date-placeholder"))
        try await s.type("2027-02-30", into: "due")
        try await s.until { entry.text == "2027-02-30" }
        try s.enter("due")
        try await s.until { entry.commits > 0 && s.element("due-error") != nil }
        #expect(AX.texts(in: s.frame).contains("No such day"))
    }

    @Test func theKeyboardWalksThroughTheMonthsAndReturnPicks() async throws {
        let entry = Entry("2027-02-14")
        let s = try await open(entry)
        defer { s.close() }
        try await s.press("due-calendar")
        try await s.until { selected(s) == "2027-02-14" && month(s) == calendarMonth(year: 2027, month: 2).title }
        let steps = [
            (kVK_RightArrow, NSRightArrowFunctionKey, "2027-02-15"), (kVK_DownArrow, NSDownArrowFunctionKey, "2027-02-22"),
            (kVK_DownArrow, NSDownArrowFunctionKey, "2027-03-01"), (kVK_LeftArrow, NSLeftArrowFunctionKey, "2027-02-28"),
            (kVK_PageDown, NSPageDownFunctionKey, "2027-03-28"), (kVK_PageUp, NSPageUpFunctionKey, "2027-02-28"),
            (kVK_UpArrow, NSUpArrowFunctionKey, "2027-02-21"),
        ]
        for (code, character, day) in steps {
            try s.key(character, code)
            try await s.until { selected(s) == day }
        }
        #expect(entry.text == "2027-02-14")
        try s.key(13, kVK_Return)
        try await s.until { s.element("due-month") == nil }
        #expect(entry.text == "2027-02-21" && entry.commits > 0)
    }

    @Test func escapeClosesTheCalendarAndNotTheDialogAround() async throws {
        let entry = Entry("2027-02-14")
        let s = try await open(entry)
        defer { s.close() }
        try await s.press("due-calendar")
        try await s.until { selected(s) != nil }
        try await s.press("due-next")
        try await s.until { month(s) == calendarMonth(year: 2027, month: 3).title }
        try s.key(27, kVK_Escape, in: s.frame)
        try await s.until { s.element("due-month") == nil }
        #expect(entry.closed == 0 && entry.text == "2027-02-14")
        try s.key(27, kVK_Escape, in: s.frame)
        try await s.until { entry.closed == 1 }
    }

    @Test func aClickedDayIsPicked() async throws {
        let entry = Entry("2027-02-14")
        let s = try await open(entry)
        defer { s.close() }
        try await s.press("due-calendar")
        try await s.press("due-2027-03-02")
        try await s.until { entry.text == "2027-03-02" && s.element("due-month") == nil }
    }
}
