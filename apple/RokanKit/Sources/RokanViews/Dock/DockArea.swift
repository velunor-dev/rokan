// Dock layout and drag previews. Use the same proposal and display scale for every dock in a pass. Publish
// automatic collapse and live docks for WindowState shortcuts and expire overrides when the dock fits again.
// Splitter identity and previews must include the page because a drag can outlive navigation. Commit against
// the geometry that supplied its limits. Tab gestures and drop zones share the dock-area coordinate space.
//
// Slides (see PanelSlide.swift) are drawing only: limits, drop zones, automatic collapse and splitters use the target.
// A terminal must not send a new grid on every frame, so on its page the centre keeps the larger of the sizes before
// and after the slide, moves with the leading edge and takes its final size once. Other pages follow each frame,
// except that a centre covered by the maximized bottom dock keeps its height until the dock hides it.
//
// The content of a bottom or side panel fades in when its tab changes. It keeps no entrance of its own on a new page,
// where the page already animates. A panel can hold a terminal, so it never moves.
//
// The catalogue has a detail panel only while something is selected. The side slides in and out for that too: when the
// panel leaves, the last model that had it lays it out until the slide ends.
//
// A lone panel with its own header receives dock controls and move actions through the environment. SwiftUI
// can reuse its accessibility container for the dock, replacing the panel identifier.
import RokanCore
import RokanKit
import SwiftUI

extension EnvironmentValues {
    @Entry var centerWithoutSide: CGFloat = 0
}

@MainActor private final class LastDetail {
    var model: DockModel?
}

public struct DockArea<Center: View>: View {
    private let model: DockModel
    private let centerMin: CGSize
    private let center: Center
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale
    @State private var slides: [Dock: PanelSlide] = [:]
    @State private var dragged: [String: [Dock: CGFloat]] = [:]
    @State private var tabFrames: [String: CGRect] = [:]
    @State private var detail = LastDetail()
    @FocusState private var focus: String?

    private let footer: AnyView?

    public init(model: DockModel, centerMin: CGSize, footer: AnyView? = nil, @ViewBuilder center: () -> Center) {
        self.model = model
        self.centerMin = centerMin
        self.footer = footer
        self.center = center()
    }

    public var body: some View {
        GeometryReader { proxy in
            content(in: proxy.size)
        }
    }

    private func content(in area: CGSize) -> some View {
        let model = scaled
        let giveWay = model.giveWay(area: area, centerMin: centerMin)
        let shown = window.dockShown[model.page] ?? []
        let auto = giveWay.subtracting(shown)
        let live = Set([Dock.leading, .bottom, .trailing].filter { !model.panels(in: $0).isEmpty })
        let maximized = model.maximized(auto: auto)
        let place = PanelPlace(page: model.page, area: area, centerMin: centerMin, dragging: dragged[model.page]?.isEmpty == false)
        let target = { (dock: Dock) in
            let stage: PanelStage = !live.contains(dock) || model.collapsed(dock, auto: auto) ? .closed
                : dock == .bottom && maximized ? .maximized : .open
            return PanelSlide.Target(stage: stage, place: place)
        }
        if live.contains(.trailing) { detail.model = model }
        let side = detail.model.flatMap { $0.page == model.page ? $0 : nil } ?? model
        let span = { (dock: Dock) in
            live.contains(dock) || dock == .trailing ? (slides[dock] ?? PanelSlide()).span(target(dock)) : .closed ... .closed
        }
        let extent = { (dock: Dock, stage: PanelStage) in
            dock == .trailing ? self.extent(dock, side, stage: stage, area: area)
                : live.contains(dock) ? self.extent(dock, model, stage: stage, area: area) : 0
        }
        let settled = Set([Dock.leading, .bottom, .trailing].filter { span($0) == .open ... .open && target($0).stage == .open })
        let bottom = span(.bottom)
        let terminal = model.page == "terminal"
        let across = [Dock.leading, .trailing]
        let width = terminal && across.contains { span($0).lowerBound != span($0).upperBound }
            ? across.reduce(area.width) { $0 - extent($1, span($1).lowerBound) } : nil
        let height = bottom.upperBound == .maximized || (terminal && bottom.lowerBound != bottom.upperBound)
            ? extent(.bottom, .maximized) - separator - extent(.bottom, bottom.lowerBound) : nil
        let stale = window.dockDrag.map { drag in drag.page != model.page || !model.catalogue.contains { $0.id == drag.panel } }
        return HStack(spacing: 0) {
            SlidingPanel(dock: .leading, target: target(.leading), slide: slide(.leading), extent: { extent(.leading, $0) }) { stage in
                if stage == .open {
                    dock(.leading, model, stage: stage, auto: auto, area: area, maximized: false)
                } else if let rail = model.rail(in: model.layout) {
                    rail()
                        .environment(\.dockControls, AnyView(DockControls(model: model, dock: .leading, collapsed: true, maximized: false)))
                        .accessibilityElement(children: .contain)
                        .accessibilityIdentifier("dock-leading")
                }
            }
            VStack(spacing: 0) {
                if bottom.lowerBound != .maximized {
                    center.environment(\.centerWithoutSide, area.width - extent(.leading, target(.leading).stage))
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .modifier(PageEntrance(terminal: terminal))
                        .id(model.page)
                        .frame(height: height)
                        .frame(minHeight: height == nil ? nil : 0, maxHeight: .infinity, alignment: .top)
                        .clipped()
                }
                if live.contains(.bottom) {
                    if bottom.lowerBound != .maximized { line }
                    SlidingPanel(dock: .bottom, target: target(.bottom), slide: slide(.bottom), extent: { extent(.bottom, $0) }) { stage in
                        dock(.bottom, model, stage: stage, auto: auto, area: area, maximized: maximized)
                    }
                    .overlay(alignment: .top) {
                        if settled.contains(.bottom),
                           let handle = handle(.bottom, model, auto: auto, area: area, length: area.height - separator) {
                            let hit = settings.theme.spacing(1)
                            handle.id(model.page).frame(height: hit).offset(y: -(separator + hit) / 2)
                        }
                    }
                }
                if let footer { footer }
            }
            .frame(width: width)
            .frame(minWidth: width == nil ? nil : 0, maxWidth: .infinity, alignment: .leading)
            .clipped()
            SlidingPanel(
                dock: .trailing, target: target(.trailing), emptied: !live.contains(.trailing), slide: slide(.trailing),
                extent: { extent(.trailing, $0) }
            ) { stage in
                dock(.trailing, side, stage: stage, auto: auto, area: area, maximized: false)
                    .modifier(PageEntrance(terminal: terminal))
                    .id(model.page)
            }
        }
        .overlay(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                handles(model, auto: auto, area: area, settled: settled)
            }
        }
        .overlay(alignment: .topLeading) {
            if let drag = window.dockDrag, stale == false {
                overlay(drag, model, auto: auto, area: area)
            }
        }
        .coordinateSpace(.named("dock-area"))
        .onPreferenceChange(DockTabFrames.self) { tabFrames = $0 }
        .onChange(of: stale == true) { _, stale in
            if stale { window.dockDrag = nil }
        }
        .onDisappear { window.dockDrag = nil }
        .onChange(of: model.page == "terminal" && live.contains { dock in
            !model.collapsed(dock, auto: auto) && localReadings(panel: model.active(in: dock)?.id ?? "")
        }, initial: true) { _, shown in
            window.showsLocalReadings = shown
        }
        .onChange(of: model.page) { dragged = [:] }
        .onChange(of: [model.page: auto], initial: true) { window.dockAuto[model.page] = auto }
        .onChange(of: [model.page: [giveWay, shown]]) { window.dockShown[model.page]?.formIntersection(giveWay) }
        .onChange(of: [model.page: live], initial: true) { window.liveDocks[model.page] = live }
        .onChange(of: window.maximized.contains(model.page) && !maximized, initial: true) { _, stale in
            if stale { window.maximized.remove(model.page) }
        }
    }

    private var scaled: DockModel {
        var model = model
        model.displayScale = displayScale
        model.previewDetail = dragged[model.page]?[.trailing]
        model.tabFrames = tabFrames
        return model
    }

    private var separator: CGFloat { CGFloat(settings.theme.metrics.separator) / displayScale }

    private var line: some View {
        settings.theme.color(.separator).frame(height: separator)
    }

    private func slide(_ dock: Dock) -> Binding<PanelSlide> {
        Binding { slides[dock] ?? PanelSlide() } set: { slides[dock] = $0 }
    }

    private func extent(_ dock: Dock, _ model: DockModel, stage: PanelStage, area: CGSize) -> CGFloat {
        let metrics = settings.theme.metrics
        switch stage {
        case .maximized: return area.height - (footer == nil ? 0 : CGFloat(metrics.h40))
        case .open:
            let size = dragged[model.page]?[dock] ?? model.size(dock, in: area, centerMin: centerMin)
            if dock == .bottom, model.active(in: dock)?.id == "overview-bottom", model.panels(in: dock).count == 1 {
                return OverviewBottom.wholeRows(size, theme: settings.theme)
            }
            return size
        case .closed:
            if dock == .leading, model.rail(in: model.layout) != nil { return DockModel.railWidth }
            return dock == .bottom ? CGFloat(metrics.h32) : 0
        }
    }

    private func dock(_ dock: Dock, _ model: DockModel, stage: PanelStage, auto: Set<Dock>, area: CGSize, maximized: Bool) -> some View {
        let collapsed = stage == .closed
        let active = model.active(in: dock)
        let panels = model.panels(in: dock)
        let results = active?.id == "batch-results" && panels.allSatisfy { $0.id == "batch-results" || $0.id == "overview-bottom" }
        let own = !collapsed && active?.header == true && (panels.count == 1 || results)
        return VStack(spacing: 0) {
            if !own {
                DockHeader(
                    model: model, dock: dock, collapsed: collapsed, maximized: maximized, area: area, centerMin: centerMin, auto: auto,
                    focus: $focus
                )
            }
            if let active, !collapsed {
                active.body()
                    .modifier(PageEntrance(terminal: true))
                    .id(active.id)
                    .modifier(ContentChange(id: dock == .leading ? "" : active.id))
                    .id(dock == .leading ? "" : model.page)
                    .environment(\.enteringPage, false)
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .environment(
                        \.dockControls,
                        own ? AnyView(DockControls(model: model, dock: dock, collapsed: false, maximized: maximized)) : nil
                    )
                    .environment(
                        \.dockMover,
                        own
                            ? DockMover(model: model, dock: dock, panel: active.id, area: area, centerMin: centerMin, auto: auto, focus: $focus)
                            : nil
                    )
            }
        }
        .frame(maxHeight: .infinity, alignment: .top)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("dock-\(dock)")
    }

    private func overlay(_ drag: DockDrag, _ model: DockModel, auto: Set<Dock>, area: CGSize) -> some View {
        let theme = settings.theme
        let zone = model.tabTarget(drag).flatMap { model.tabFrames[$0.id] }
            ?? model.zones(in: area, centerMin: centerMin, auto: auto).first { $0.frame.contains(drag.location) }?.frame
        return ZStack(alignment: .topLeading) {
            if let zone {
                Rectangle()
                    .fill(theme.color(.selectionRow))
                    .opacity(0.5)
                    .frame(width: zone.width, height: zone.height)
                    .offset(x: zone.minX, y: zone.minY)
            }
            Text(model.catalogue.first { $0.id == drag.panel }?.title ?? "")
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.text))
                .padding(theme.spacing(1))
                .background(theme.color(.panelRaised))
                .offset(x: drag.location.x + theme.spacing(2), y: drag.location.y + theme.spacing(2))
        }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    @ViewBuilder private func handles(
        _ model: DockModel, auto: Set<Dock>, area: CGSize, settled: Set<Dock>
    ) -> some View {
        let hit = settings.theme.spacing(1)
        if settled.contains(.leading), let handle = handle(.leading, model, auto: auto, area: area, length: area.width) {
            handle
                .id(model.page)
                .frame(width: hit, height: area.height)
                .offset(x: extent(.leading, model, stage: .open, area: area) - hit / 2)
        }
        if settled.contains(.trailing), let handle = handle(.trailing, model, auto: auto, area: area, length: area.width) {
            let hit = settings.theme.spacing(1) + CGFloat(settings.theme.metrics.accentLine)
            handle
                .id(model.page)
                .frame(width: hit, height: area.height)
                .offset(x: area.width - extent(.trailing, model, stage: .open, area: area) - hit / 2)
        }
    }

    private func handle(_ dock: Dock, _ model: DockModel, auto: Set<Dock>, area: CGSize, length: CGFloat) -> SplitHandle? {
        guard let limits = model.limits(dock, in: area, centerMin: centerMin, auto: auto) else { return nil }
        let first = dock == .leading
        let share = { (size: CGFloat) in Float(first ? size / length : 1 - size / length) }
        let range = first ? share(limits.lowerBound)...share(limits.upperBound) : share(limits.upperBound)...share(limits.lowerBound)
        let (area, centerMin, scale, page) = (area, centerMin, displayScale, model.page)
        return SplitHandle(
            id: "dock-splitter-\(dock)", axis: dock == .bottom ? .vertical : .horizontal,
            ratio: share(extent(dock, model, stage: .open, area: area)), length: length, range: range,
            step: Float(settings.theme.spacing(dock == .trailing ? 6 : 3) / length),
            reset: dock == .trailing ? { @MainActor in Task { await model.resetDetail() } } : nil
        ) { ratio, done in
            let size = ((first ? CGFloat(ratio) : 1 - CGFloat(ratio)) * length * scale).rounded() / scale
            dragged[page, default: [:]][dock] = dock == .trailing ? model.snappedDetail(size) : size
            guard done else { return }
            Task {
                await model.resize(dock, to: size, in: area, centerMin: centerMin, auto: auto)
                dragged[page]?[dock] = nil
            }
        }
    }
}
