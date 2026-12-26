// Tests dock drop zones and drag ownership. Compare save counts by delta because mockCalls is cumulative.
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

private extension DockScene {
    func drag(_ panel: String, at location: CGPoint, page: String = "terminal") -> DockDrag {
        DockDrag(page: page, panel: panel, location: location)
    }
}

@MainActor struct DockDragTests {
    private let s: DockScene
    init() async throws { s = try await DockScene() }

    private static let area = CGSize(width: 1200, height: 800)
    private static let centerMin = CGSize(width: 360, height: 200)
    private static let bottomPoint = CGPoint(x: 600, y: 700)

    @Test func dragOwnershipSurvivesCancellationAndForeignReleases() async throws {
        let model = s.model()
        model.drag("a", to: Self.bottomPoint, starting: true)
        #expect(s.window.dockDrag == s.drag("a", at: Self.bottomPoint))
        model.drag("a", to: .zero, starting: false)
        #expect(s.window.dockDrag == s.drag("a", at: .zero))
        s.window.dockDrag = nil
        model.drag("a", to: Self.bottomPoint, starting: false)
        #expect(s.window.dockDrag == nil)
        s.model("overview").drag("a", to: Self.bottomPoint, starting: true)
        model.drag("a", to: .zero, starting: false)
        #expect(s.window.dockDrag == s.drag("a", at: Self.bottomPoint, page: "overview"))
        model.drag("b", to: .zero, starting: true)
        #expect(s.window.dockDrag == s.drag("b", at: .zero))

        model.drag("a", to: Self.bottomPoint, starting: true)
        #expect(!model.release("b"))
        #expect(!s.model("overview").release("a"))
        #expect(s.window.dockDrag != nil)
        #expect(model.release("a"), "Only the owner can finish the new drag")
        #expect(s.window.dockDrag == nil)
        #expect(!model.release("a"))
    }

    @Test(arguments: [false, true]) func zonesNeverOverlap(maximized: Bool) async throws {
        let model = s.model()
        let empty = s.model(panels: ["a", "b"])
        #expect(empty.zone(at: CGPoint(x: 1190, y: 400), in: Self.area, centerMin: Self.centerMin, auto: []) == .trailing)
        if maximized { s.window.maximized.insert("terminal") }
        let sizes = [300.0, 400, 600, 1200].flatMap { width in
            [200.0, 800].map { CGSize(width: width, height: $0) }
        }
        for size in maximized ? [Self.area] : sizes {
            let zones = model.zones(in: size, centerMin: Self.centerMin, auto: [])
            #expect(zones.count == 3)
            for (i, a) in zones.enumerated() {
                for b in zones[(i + 1)...] {
                    #expect(a.frame.intersection(b.frame).isEmpty, "\(a.dock) \(b.dock) at \(size)")
                }
                if a.dock != .bottom { #expect(a.frame.width <= size.width / 3) }
            }
            if maximized {
                let bottom = try #require(zones.first { $0.dock == .bottom }?.frame)
                #expect(bottom.height == size.height / 2 && bottom.maxY == size.height)
            }
        }
    }

    @Test func droppingOnAnotherTabPersistsTheOrderWithoutChangingSelection() async throws {
        for dock in [Dock.leading, .trailing, .bottom] {
            var layout = settled(stored: nil, panels: [])
            layout[dock].panels = ["a", "hidden", "b", "c"]
            layout[dock].size = 280
            try await s.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout)).get()
            var model = s.model()
            let before = s.saves
            let point = switch dock {
            case .leading: CGPoint(x: 120, y: 16)
            case .trailing: CGPoint(x: 1050, y: 16)
            case .bottom: CGPoint(x: 120, y: 536)
            }
            model.tabFrames["c"] = CGRect(x: point.x - 20, y: point.y - 12, width: 40, height: 24)
            await model.drop(s.drag("a", at: point), in: Self.area, centerMin: Self.centerMin, auto: [])
            let saved = try #require(s.fixture.app.settings().layout(page: "terminal"))
            #expect(saved[dock].panels == ["b", "hidden", "c", "a"])
            #expect(saved[dock].size == 280)
            #expect(s.model().active(in: dock)?.id == "a")
            #expect(s.saves == before + 1)
            #expect(model.neighbor("a", in: dock, by: 1) == nil)
            #expect(model.neighbor("b", in: dock, by: -1) == nil)
            let left = try #require(model.neighbor("a", in: dock, by: -1))
            await model.reorder("a", to: left, in: dock)
            #expect(model.layout[dock].panels == ["b", "a", "c"])
            let right = try #require(model.neighbor("a", in: dock, by: 1))
            await model.reorder("a", to: right, in: dock)
            #expect(model.layout[dock].panels == ["b", "c", "a"])
        }
    }

    @Test(arguments: ["own", "outside", "removed", "otherPage"])
    func invalidDropsLeaveLayoutAlone(reason: String) async throws {
        let model = s.model(panels: reason == "removed" ? ["b", "c"] : ["a", "b", "c"])
        let point = reason == "own" ? CGPoint(x: 100, y: 300) : reason == "outside" ? CGPoint(x: 600, y: 300) : Self.bottomPoint
        let drag = s.drag("a", at: point, page: reason == "otherPage" ? "overview" : "terminal")
        await model.drop(drag, in: Self.area, centerMin: Self.centerMin, auto: [])
        #expect(s.settings.layout(page: "terminal") == nil)
    }

    @Test(arguments: [false, true]) func droppingMovesAndRevealsPanel(collapsed: Bool) async throws {
        if collapsed {
            var layout = settled(stored: nil, panels: [])
            layout.bottom.collapsed = true
            try await s.settings.editLayout(page: "terminal", panels: [], edit: .replace(layout: layout)).get()
        }
        let model = s.model()
        await model.drop(s.drag("a", at: Self.bottomPoint), in: Self.area, centerMin: Self.centerMin, auto: [])
        #expect(model.panels(in: .bottom).map(\.id) == ["b", "a"])
        let stored = s.settings.layout(page: "terminal")
        #expect(stored?.bottom.collapsed == false && stored?.bottom.active == "a")
    }
}
