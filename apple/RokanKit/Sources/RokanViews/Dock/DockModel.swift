// Page dock geometry and interactions. Resolve stored layouts against the current catalogue and route edits through
// WindowState.editLayout. Fit docks without rewriting saved sizes. Use the same effective sizes for rendering,
// collapse, splitter origins and drop zones. Side separators are internal, only the bottom separator consumes space.
//
// Persist whole points at 100% scale. Compare limits in those units with a small rounding allowance so an exact
// minimum still fits after scaling. Snap detail widths to the grid. A dragged or manually reopened detail can
// displace the sidebar even though detail normally collapses first.
//
// Keep drop zones disjoint and reachable for empty docks. Only the start of a gesture may claim a drag, so clearing
// it in DockArea cancels the rest of that gesture. Reject drops from other pages or outside the current catalogue.
import CoreGraphics
import RokanCore
import RokanKit
import SwiftUI

public struct Panel: Identifiable {
    public let id: String
    public let title: String
    public let icon: Icon
    public let dock: Dock
    public let summary: String?
    public let count: Int
    public let header: Bool
    public let accessory: (@MainActor () -> AnyView)?
    public let brief: (@MainActor () -> AnyView)?
    public let rail: (@MainActor () -> AnyView)?
    public let body: @MainActor () -> AnyView

    public init(
        id: String, title: String, icon: Icon, dock: Dock, summary: String? = nil, count: Int = 0,
        header: Bool = false, accessory: (@MainActor () -> AnyView)? = nil, brief: (@MainActor () -> AnyView)? = nil,
        rail: (@MainActor () -> AnyView)? = nil, body: @escaping @MainActor () -> AnyView
    ) {
        self.id = id
        self.title = title
        self.icon = icon
        self.dock = dock
        self.summary = summary
        self.count = count
        self.header = header
        self.accessory = accessory
        self.brief = brief
        self.rail = rail
        self.body = body
    }
}

@MainActor public struct DockModel {
    let page: String
    let catalogue: [Panel]
    let settings: SettingsStore
    let window: WindowState
    var displayScale: CGFloat = 2
    var previewDetail: CGFloat?
    var tabFrames: [String: CGRect] = [:]

    public init(page: String, panels: [Panel], settings: SettingsStore, window: WindowState) {
        self.page = page
        catalogue = panels
        self.settings = settings
        self.window = window
    }

    private var slots: [PanelSlot] { catalogue.map { PanelSlot(id: $0.id, dock: $0.dock) } }
    private var metrics: Metrics { settings.theme.metrics }
    private var line: CGFloat { CGFloat(metrics.separator) / displayScale }

    var layout: PageLayout { arrange(stored: settings.layout(page: page), panels: slots) }

    func panels(in dock: Dock) -> [Panel] {
        layout[dock].panels.compactMap { id in catalogue.first { $0.id == id } }
    }

    func active(in dock: Dock) -> Panel? {
        let active = layout[dock].active
        return catalogue.first { $0.id == active }
    }

    static let railWidth: CGFloat = 52

    func rail(in layout: PageLayout) -> (@MainActor () -> AnyView)? {
        catalogue.first { $0.rail != nil && layout.leading.panels.contains($0.id) }?.rail
    }

    func size(_ dock: Dock) -> CGFloat {
        if let stored = settings.layout(page: page)?[dock].size {
            let points = CGFloat(stored) * CGFloat(metrics.scale)
            return dock == .trailing ? snappedDetail(points) : points
        }
        return standard(dock)
    }

    func size(_ dock: Dock, in area: CGSize, centerMin: CGSize) -> CGFloat {
        size(dock, layout, in: area, centerMin: centerMin)
    }

    func autoCollapsed(area: CGSize, centerMin: CGSize) -> Set<Dock> {
        giveWay(area: area, centerMin: centerMin).subtracting(window.dockShown[page] ?? [])
    }

    func giveWay(area: CGSize, centerMin: CGSize) -> Set<Dock> {
        guard settings.snapshot.autoCollapse else { return [] }
        let layout = self.layout
        let gives = { (dock: Dock, otherCollapsed: Bool) in
            !layout[dock].panels.isEmpty && !layout[dock].collapsed
                && self.size(dock, layout, in: area, centerMin: centerMin)
                    > self.room(dock, layout, in: area, centerMin: centerMin, otherCollapsed: otherCollapsed)
        }
        var auto: Set<Dock> = []
        if previewDetail == nil && gives(.trailing, layout.leading.collapsed) { auto.insert(.trailing) }
        let keepDetail = previewDetail != nil || (auto.contains(.trailing) && window.dockShown[page]?.contains(.trailing) == true)
        if gives(.leading, !keepDetail) { auto.insert(.leading) }
        if !window.maximized.contains(page) && gives(.bottom, true) { auto.insert(.bottom) }
        return auto
    }

    func collapsed(_ dock: Dock, auto: Set<Dock>) -> Bool {
        window.pendingDocks[page]?[dock]?.collapsed ?? (layout[dock].collapsed || auto.contains(dock))
    }

    func limits(_ dock: Dock, in area: CGSize, centerMin: CGSize, auto: Set<Dock>) -> ClosedRange<CGFloat>? {
        let scale = CGFloat(metrics.scale)
        return stored(dock, in: area, centerMin: centerMin, auto: auto).map { $0.lowerBound * scale...$0.upperBound * scale }
    }

    func maximized(auto: Set<Dock>) -> Bool {
        window.maximized.contains(page) && !layout.bottom.panels.isEmpty && !collapsed(.bottom, auto: auto)
    }

    @discardableResult func toggleFromControl(_ dock: Dock) -> Task<Void, Never> {
        let token = UUID()
        let next = !collapsed(dock, auto: window.dockAuto[page] ?? [])
        window.pendingDocks[page, default: [:]][dock] = (next, token)
        return Task {
            await toggle(dock)
            if window.pendingDocks[page]?[dock]?.token == token { window.pendingDocks[page]?[dock] = nil }
        }
    }

    func toggle(_ dock: Dock) async {
        await window.toggle(dock, page: page, panels: slots, settings: settings)
    }

    func resize(_ dock: Dock, to points: CGFloat, in area: CGSize, centerMin: CGSize, auto: Set<Dock>) async {
        guard let limits = stored(dock, in: area, centerMin: centerMin, auto: auto) else { return }
        let points = dock == .trailing ? snappedDetail(points) : points
        let size = min(max(unscaled(points), limits.lowerBound), limits.upperBound)
        await edit(.size(dock: dock, size: UInt32(size)))
        if dock == .trailing && settings.snapshot.autoCollapse
            && points > room(.trailing, layout, in: area, centerMin: centerMin, otherCollapsed: layout.leading.collapsed)
        {
            window.prefer(.trailing, page: page)
        }
    }

    func snappedDetail(_ points: CGFloat) -> CGFloat {
        let grid = settings.theme.spacing(6)
        return min(max((points / grid).rounded() * grid, CGFloat(metrics.detailMin)), CGFloat(metrics.detailMax))
    }

    func resetDetail() async {
        await edit(.size(dock: .trailing, size: nil))
    }

    func select(_ panel: String) async {
        await edit(.activate(panel: panel))
    }

    func move(_ panel: String, to dock: Dock) async {
        guard !layout[dock].panels.contains(panel) else { return }
        await edit(.move(panel: panel, dock: dock))
        if active(in: dock)?.id == panel { window.prefer(dock, page: page) }
    }

    func neighbor(_ panel: String, in dock: Dock, by offset: Int) -> String? {
        let ids = layout[dock].panels
        guard let index = ids.firstIndex(of: panel), ids.indices.contains(index + offset) else { return nil }
        return ids[index + offset]
    }

    func reorder(_ panel: String, to target: String, in dock: Dock) async {
        guard panel != target else { return }
        await edit(.reorder(dock: dock, panel: panel, target: target))
    }

    func zones(in area: CGSize, centerMin: CGSize, auto: Set<Dock>) -> [(dock: Dock, frame: CGRect)] {
        let layout = self.layout
        let maximized = maximized(auto: auto)
        let reach = { (dock: Dock, cap: CGFloat) in
            let shown = if dock == .bottom && maximized {
                area.height
            } else if layout[dock].panels.isEmpty || layout[dock].collapsed || auto.contains(dock) {
                CGFloat(0)
            } else {
                self.size(dock, layout, in: area, centerMin: centerMin)
            }
            return min(max(shown, self.standard(dock)), cap)
        }
        let leading = reach(.leading, area.width / 3)
        let trailing = reach(.trailing, area.width / 3)
        let bottom = reach(.bottom, area.height / 2)
        return [
            (.leading, CGRect(x: 0, y: 0, width: leading, height: area.height)),
            (.trailing, CGRect(x: area.width - trailing, y: 0, width: trailing, height: area.height)),
            (.bottom, CGRect(x: leading, y: area.height - bottom, width: area.width - leading - trailing, height: bottom)),
        ]
    }

    func zone(at point: CGPoint, in area: CGSize, centerMin: CGSize, auto: Set<Dock>) -> Dock? {
        zones(in: area, centerMin: centerMin, auto: auto).first { $0.frame.contains(point) }?.dock
    }

    func tabTarget(_ drag: DockDrag) -> (dock: Dock, id: String)? {
        let layout = self.layout
        for dock in [Dock.leading, .bottom, .trailing] where layout[dock].panels.contains(drag.panel) {
            if let id = layout[dock].panels.first(where: { tabFrames[$0]?.contains(drag.location) == true }) {
                return (dock, id)
            }
        }
        return nil
    }

    func drop(_ drag: DockDrag, in area: CGSize, centerMin: CGSize, auto: Set<Dock>) async {
        guard drag.page == page, catalogue.contains(where: { $0.id == drag.panel }) else { return }
        if let target = tabTarget(drag) {
            await reorder(drag.panel, to: target.id, in: target.dock)
        } else if let dock = zone(at: drag.location, in: area, centerMin: centerMin, auto: auto) {
            await move(drag.panel, to: dock)
        }
    }

    func drag(_ panel: String, to location: CGPoint, starting: Bool) {
        guard starting || owns(panel) else { return }
        window.dockDrag = DockDrag(page: page, panel: panel, location: location)
    }

    @discardableResult func release(_ panel: String) -> Bool {
        guard owns(panel) else { return false }
        window.dockDrag = nil
        return true
    }

    func toggleMaximized() {
        if window.maximized.remove(page) == nil { window.maximized.insert(page) }
    }

    private func owns(_ panel: String) -> Bool {
        window.dockDrag.map { $0.page == page && $0.panel == panel } == true
    }

    private func edit(_ change: LayoutEdit) async {
        await window.editLayout(page: page, panels: slots, settings: settings, change)
    }

    private func stored(_ dock: Dock, in area: CGSize, centerMin: CGSize, auto: Set<Dock>) -> ClosedRange<CGFloat>? {
        if dock == .trailing { return unscaled(CGFloat(metrics.detailMin))...unscaled(CGFloat(metrics.detailMax)) }
        let space = room(dock, layout, in: area, centerMin: centerMin, otherCollapsed: collapsed(.trailing, auto: auto))
        let lower = unscaled(CGFloat(metrics.dockMin))
        let upper = min(unscaled(space), unscaled(CGFloat(metrics.dockMax)))
        return upper < lower ? nil : lower...upper
    }

    private func standard(_ dock: Dock) -> CGFloat {
        let size = switch dock {
        case .leading: metrics.sidebarWidth
        case .bottom: metrics.bottomHeight
        case .trailing: metrics.detailWidth
        }
        return CGFloat(size)
    }

    private func unscaled(_ points: CGFloat) -> CGFloat {
        (points / CGFloat(metrics.scale) + 0.01).rounded(.down)
    }

    private func size(_ dock: Dock, _ layout: PageLayout, in area: CGSize, centerMin: CGSize) -> CGFloat {
        let space = room(dock, layout, in: area, centerMin: centerMin, otherCollapsed: true)
        if dock == .trailing {
            if let previewDetail { return previewDetail }
            if window.dockShown[page]?.contains(.trailing) == true { return size(dock) }
            let grid = settings.theme.spacing(6)
            return min(size(dock), max(standard(dock), (space / grid).rounded(.down) * grid))
        }
        if dock == .bottom, layout.bottom.size == nil, layout.bottom.active == "batch-results" {
            let table = CGFloat(metrics.h44 + metrics.h28 + metrics.h32 * 7 + metrics.h40)
            let height = metrics.h32 * (window.batch.expanded.isEmpty ? 6 : 10)
            return max(CGFloat(metrics.dockMin), min(CGFloat(height), area.height - table - line))
        }
        if dock == .bottom, page == "ai", layout.bottom.size == nil, layout.bottom.active == "ai-history" {
            let rows = CGFloat(metrics.h44 * 2 + metrics.h28 + metrics.h32 * 5)
            return max(standard(dock), min(CGFloat(metrics.dockMax), area.height - rows - line))
        }
        if dock == .bottom, page == "containers", layout.bottom.size == nil, layout.bottom.active == "container-console" {
            let rows = CGFloat(metrics.h44 + metrics.h32 * 5 + metrics.h28 * 3)
            return max(standard(dock), min(CGFloat(metrics.dockMax), area.height - rows - line))
        }
        return min(size(dock), max(standard(dock), space))
    }

    private func room(_ dock: Dock, _ layout: PageLayout, in area: CGSize, centerMin: CGSize, otherCollapsed: Bool) -> CGFloat {
        switch dock {
        case .leading:
            area.width - centerMin.width
                - across(.trailing, layout, collapsed: otherCollapsed, in: area, centerMin: centerMin)
        case .trailing:
            area.width - centerMin.width
                - across(.leading, layout, collapsed: otherCollapsed, in: area, centerMin: centerMin)
        case .bottom: area.height - centerMin.height - line
        }
    }

    private func across(_ dock: Dock, _ layout: PageLayout, collapsed: Bool, in area: CGSize, centerMin: CGSize) -> CGFloat {
        if collapsed { return dock == .leading && rail(in: layout) != nil ? Self.railWidth : 0 }
        if layout[dock].panels.isEmpty { return 0 }
        return size(dock, layout, in: area, centerMin: centerMin)
    }
}

extension PageLayout {
    subscript(_ dock: Dock) -> DockState {
        get {
            switch dock {
            case .leading: leading
            case .bottom: bottom
            case .trailing: trailing
            }
        }
        set {
            switch dock {
            case .leading: leading = newValue
            case .bottom: bottom = newValue
            case .trailing: trailing = newValue
            }
        }
    }
}
