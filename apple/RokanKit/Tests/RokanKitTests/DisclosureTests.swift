// Groups that fold in SwiftUI lists. A toggle must start from the old layout and end in the layout of a flat list, so
// measure the heading of the next group right after the toggle and again once it rests.
import AppKit
import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct DisclosureTests {
    private static func groups(_ count: Int) -> [QuickGroup] {
        ["first", "second"].map { name in
            QuickGroup(name: name, title: name, items: (0..<count).map {
                QuickCommand(id: "\(name)-\($0)", name: "\(name) \($0)", command: "true", group: name, click: .fill, modified: 0)
            }, plugin: false)
        }
    }

    private static func show(_ s: StoreScene, rows: Int, reduced: Bool = false, move: ((String, String) -> Void)? = nil) {
        s.show(
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    QuickGroups(groups: groups(rows), move: move) { item, _ in
                        Text(item.name).frame(height: 20).accessibilityIdentifier(item.id)
                    }
                }
            }
            .environment(\._accessibilityReduceMotion, reduced)
        )
    }

    private static func heading(_ name: String, in window: NSWindow) -> NSObject? {
        AX.all(in: window).first { AX.name($0).hasPrefix(name + ",") || AX.name($0) == name }
    }

    @Test(arguments: [(3, false, true), (51, false, false), (3, true, false)])
    func aGroupSlidesOnlyWhenItIsShortAndMotionIsOn(rows: Int, reduced: Bool, slides: Bool) async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        Self.show(s, rows: rows, reduced: reduced)
        try await s.until { s.element("first-0") != nil }
        func second() -> CGFloat? { Self.heading("second", in: s.frame).map { AX.frame($0).midY } }
        func toggle() throws {
            AX.press(try #require(Self.heading("first", in: s.frame)))
            s.hosting.layoutSubtreeIfNeeded()
        }
        let height = 20 * CGFloat(rows)
        let first = AX.frame(try #require(Self.heading("first", in: s.frame)))
        let closed = first.midY - first.height
        let open = closed - height
        func near(_ place: CGFloat) -> Bool { second().map { abs($0 - place) < height / 4 } ?? false }
        try toggle()
        #expect(near(slides ? open : closed))
        try await s.until { second() == closed && s.element("first-0") == nil }
        try toggle()
        #expect(near(closed) == slides)
        try await s.until { s.element("first-0") != nil && (second().map { $0 == open } ?? (rows > 50)) }
    }

    private static func toggles(in window: NSWindow) -> [NSObject] {
        let values = [L("ui-group-collapse"), L("ui-group-expand")]
        return AX.all(in: window).filter { values.contains(AX.value($0)) }.sorted { AX.frame($0).midY > AX.frame($1).midY }
    }

    private static func checkFold(
        in window: NSWindow, height: CGFloat, below: @escaping () -> CGFloat?, until: (@MainActor () -> Bool) async throws -> Void
    ) async throws {
        let open = try #require(below())
        func near(_ place: CGFloat) -> Bool { below().map { abs($0 - place) < 10 } ?? false }
        for (from, to) in [(open, open + height), (open + height, open)] {
            AX.press(try #require(toggles(in: window).first))
            window.contentView?.layoutSubtreeIfNeeded()
            #expect(near(from))
            try await until { near(to) }
        }
        try await until { below() == open }
    }

    @Test func composeGroupsSlide() async throws {
        let s = try await ShellScene.make(page: .containers)
        AX.enable(true)
        defer {
            AX.enable(false)
            s.close()
        }
        try await s.until { Self.toggles(in: s.frame).count > 1 }
        let count = try #require(s.stores.containers.snapshot.groups.first).count
        let height = CGFloat(count) * CGFloat(s.settings.theme.metrics.h32)
        try await Self.checkFold(in: s.frame, height: height, below: { AX.frame(Self.toggles(in: s.frame)[1]).midY }) { try await s.until($0) }
    }

    @Test func importGroupsSlide() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let model = ImportModel(importer: s.stores.importer, window: s.window, picker: PickerDouble(nil))
        await model.begin()
        s.show(ScrollView { ImportRows(model: model, grid: ImportGrid(s.fixture.model.settings.theme, width: 900)) })
        try await s.until { s.element("import-key-0") != nil && s.element("import-skipped-0") != nil }
        let height = try #require(AX.frame("import-section-0", in: s.frame)).minY - (try #require(AX.frame("import-skipped-0", in: s.frame))).minY
        try await Self.checkFold(in: s.frame, height: height, below: { AX.frame("import-key-0", in: s.frame)?.maxY }) { try await s.until($0) }
    }
}
