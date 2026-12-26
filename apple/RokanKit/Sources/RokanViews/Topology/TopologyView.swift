// The forwards between the hosts of the list, as cards and lines. The core tells which there are, what they say, where they
// stand and which one an arrow key reaches. This view holds only what the pointer and the keyboard are at.
//
// A graph that fits stands in the middle of the area, on whole points. A larger one scrolls in both directions.
//
// The pointer is followed for the graph as a whole: a line has no view of its own, and the dot of a host sticks out of its
// card, so the card must stay hovered while the pointer is on the dot.
//
// The graph is one stop of the keyboard and the tray the next. The focus is only shown once a key was used: a click also
// puts it here, but shows the selection. A place is kept by the host or the line, so it stays when others appear. It goes
// with a host from one stop to the other, and to what is left when its host is gone.
//
// Return and the menu key act on what they are at only once it is visible with the room around it, as far as that fits, and
// scroll to it before.
// The view also follows it when it moves within the content, but not when only its text or its size changes: a delay does so
// every few seconds, and who has scrolled away stays there.
//
// While a forward is drawn, its target is looked for again whenever something moves under the pointer. It is only opened for
// the target that was shown. When one of its two hosts is gone or takes no forward any more, the drag ends. The keys of the
// graph and the tray wait for its end.
//
// A selected host dims what has nothing to do with it, a selected line dims nothing, and a drag dims the hosts that take no
// forward.
import RokanCore
import RokanKit
import SwiftUI

struct TopologyView: View {
    let actions: HostActions
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @State private var layout = TopologyLayout()

    var body: some View {
        let theme = settings.theme
        let topology = app.tunnels.topology(hosts.shown())
        let scene = layout.place(topology, theme: theme)
        VStack(spacing: 0) {
            OverviewNote {
                HStack(spacing: theme.spacing(3)) {
                    TopologySample(text: topology.labels.tunnel, direct: false)
                    TopologySample(text: topology.labels.plain, direct: true)
                    Text(verbatim: topology.labels.direction)
                }
            } trailing: {
                if let note = topology.note { Text(verbatim: note).accessibilityIdentifier("topology-note") }
            }
            TopologyBoard(topology: topology, scene: scene, before: layout.before, turn: layout.turn, actions: actions)
        }
        .topologyClaim()
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("topology")
    }
}

private enum TopologySpot: Hashable {
    case host(String), link(TopologyKey)
}

private struct TopologyBoard: View {
    let topology: Topology
    let scene: TopologyScene
    let before: [TopologyKey: TopologyStroke]
    let turn: Int
    let actions: HostActions
    @Environment(AppModel.self) private var app
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @State private var drag = TopologyDrag()
    @State private var hovered: TopologySpot?
    @State private var spot: TopologySpot?
    @State private var chip: String?
    @State private var menu: String?
    @State private var clicked: Stop?
    @State private var reveal: [Stop: Int] = [:]
    @FocusState private var focus: Stop?
    @ControlMotion private var motion

    private enum Stop: Hashable {
        case graph, tray
    }

    var body: some View {
        let theme = settings.theme
        let waiting = topology.loading && topology.links.isEmpty
        VStack(spacing: 0) {
            graph.overlay {
                if waiting {
                    Spinner()
                } else if topology.links.isEmpty && !topology.idle.isEmpty {
                    VStack(spacing: theme.spacing(0)) {
                        Text(verbatim: topology.labels.empty).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textEmphasis))
                        Text(verbatim: topology.labels.emptyHint).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    }
                    .multilineTextAlignment(.center)
                    .padding(theme.spacing(3))
                    .allowsHitTesting(false)
                    .accessibilityElement(children: .combine)
                    .accessibilityIdentifier("topology-empty")
                }
            }
            if !topology.idle.isEmpty && !waiting { tray }
        }
        .overlay {
            if drag.source != nil { TopologyDragLayer(drag: drag, metrics: scene.metrics, start: start) }
        }
        .coordinateSpace(.named(TopologyDrag.space))
        .onChange(of: topology) {
            aim()
            settle()
        }
        .onChange(of: turn, aim)
        .onChange(of: app.lockGeneration) { drag.end() }
        .onDisappear { drag.end() }
        .onChange(of: focus) {
            if focus != clicked { clicked = nil }
            enter()
            show(focus)
        }
        .onChange(of: item.map(scene.place).map { CGPoint(x: $0.midX, y: $0.minY) }) { show(.graph) }
    }

    private var graph: some View {
        let metrics = scene.metrics
        let chosen = topology.hosts.firstIndex(where: \.selected)
        return GeometryReader { proxy in
            let view = proxy.size
            let size = CGSize(width: max(view.width, scene.size.width + 2 * metrics.margin), height: max(view.height, scene.size.height + 2 * metrics.margin))
            let corner = CGPoint(x: ((size.width - scene.size.width) / 2).rounded(.down), y: ((size.height - scene.size.height) / 2).rounded(.down))
            ScrollView([.horizontal, .vertical]) {
                ZStack(alignment: .topLeading) {
                    TopologyGround(step: metrics.grid)
                        .contentShape(Rectangle())
                        .onTapGesture { point in tap(point - corner) }
                    ZStack(alignment: .topLeading) {
                        ForEach(topology.links.indexed, id: \.element.key) { index, link in label(link, index, chosen: chosen) }
                        ForEach(topology.hosts.indexed.map { (index: $0, id: scene.hosts[$0], host: $1) }, id: \.id) { index, id, host in
                            card(host, id: id, index, chosen: chosen)
                        }
                        TopologyLines(scene: scene, before: before, looks: topology.links.map { look($0, chosen: chosen) }, theme: settings.theme,
                                      turn: turn, step: Double(turn))
                        ForEach(topology.hosts.indexed.map { (index: $0, id: scene.hosts[$0], host: $1) }, id: \.id) { index, id, host in
                            dot(host, id: id, at: scene.grip(index))
                        }
                    }
                    .frame(width: scene.size.width, height: scene.size.height, alignment: .topLeading)
                    .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(TopologyDrag.space)) } action: {
                        drag.graph = $0
                        aim()
                    }
                    .offset(x: corner.x, y: corner.y)
                }
                .animation(motion.move(motion.tokens.row), value: turn)
                .trackingTransition(turn)
                .frame(width: size.width, height: size.height, alignment: .topLeading)
                .onContinuousHover { phase in
                    if case .active(let point) = phase { hover(point - corner) } else { hover(nil) }
                }
                .background {
                    ScrollReach(key: reveal[.graph]) { _ in
                        item.map { room($0).offsetBy(dx: corner.x, dy: corner.y) }
                    }
                    .accessibilityHidden(true)
                }
                .overlayScrollers()
            }
            .scrollBounceBehavior(.basedOnSize, axes: [.horizontal, .vertical])
        }
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(TopologyDrag.space)) } action: {
            drag.area = $0
            aim()
        }
        .modifier(TopologyKeys(focus: $focus, stop: .graph, enabled: !topology.hosts.isEmpty, held: drag.source != nil, move: step, pick: { reached(pick) },
                               menu: { reached(openMenu) }))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("topology-graph")
    }

    private var tray: some View {
        let theme = settings.theme
        return HStack(spacing: 0) {
            Text(verbatim: topology.labels.idle).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).fixedSize()
                .padding(.leading, theme.spacing(2))
            ScrollViewReader { proxy in
                ScrollView(.horizontal) {
                    HStack(spacing: 0) {
                        ForEach(topology.idle, id: \.connection) { host in
                            if let id = host.connection { idle(host, id: id).id(id) }
                        }
                    }
                    .padding(.horizontal, theme.spacing(0))
                    .coordinateSpace(.named(Stop.tray))
                    .frame(height: CGFloat(theme.metrics.h48))
                    .overlayScrollers()
                }
                .onChange(of: reveal[.tray]) { if let chip { proxy.scrollTo(chip) } }
            }
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(TopologyDrag.space)) } action: {
                drag.tray = $0
                aim()
            }
        }
        .frame(height: CGFloat(theme.metrics.h48))
        .background(theme.color(.background))
        .overlay(alignment: .top) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)).allowsHitTesting(false) }
        .modifier(TopologyKeys(focus: $focus, stop: .tray, enabled: true, held: drag.source != nil, move: walk, pick: { reached(pick) }, menu: { reached(openMenu) }))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("topology-idle")
    }

    private func card(_ host: TopologyHost, id: String, _ index: Int, chosen: Int?) -> some View {
        let origin = scene.card(index).origin
        let near = chosen.map { chosen in
            chosen == index || topology.links.contains { [Int($0.ends.from), Int($0.ends.to)].sorted() == [chosen, index].sorted() }
        }
        return TopologyCard(id: id, host: host, metrics: scene.metrics, current: shown == .host(id), target: drag.target == id,
                            dimmed: near == false || refuses(host)) { choose(id, spot: .host(id)) }
            .modifier(TopologyMenu(host: host, actions: actions, opened: $menu) { focus = .graph })
            .offset(x: origin.x, y: origin.y)
    }

    private func label(_ link: TopologyLink, _ index: Int, chosen: Int?) -> some View {
        let frame = scene.label(index)
        let area = Path { $0.addRects(scene.rows(index).map { $0.offsetBy(dx: -frame.minX, dy: -frame.minY) }) }
        return TopologyLabel(link: link, box: scene.strokes[index].box.width, area: area, metrics: scene.metrics, current: shown == .link(link.key),
                             hovered: hovered == .link(link.key), dimmed: look(link, chosen: chosen).dimmed) { choose(link.key) }
            .frame(width: frame.width, height: frame.height)
            .offset(x: frame.minX, y: frame.minY)
    }

    @ViewBuilder private func dot(_ host: TopologyHost, id: String, at place: CGPoint) -> some View {
        if host.canForward {
            let side = (scene.metrics.dot + 2 * scene.metrics.halo) / 2
            grip(id, shown: hovered == .host(id) || shown == .host(id)).offset(x: place.x - side, y: place.y - side)
        }
    }

    private func grip(_ id: String, shown: Bool) -> some View {
        let shown = drag.source.map { $0 == id } ?? shown
        return TopologyDot(metrics: scene.metrics)
            .rokanTooltip(shown && drag.source == nil ? topology.labels.drag : "")
            .modifier(TopologyGrip(id: id, drag: drag, move: follow, drop: drop))
            .opacity(shown ? 1 : 0)
            .animation(motion.hover, value: shown)
            .allowsHitTesting(shown)
    }

    private func idle(_ host: TopologyHost, id: String) -> some View {
        TopologyChip(id: id, host: host, current: focus == .tray && clicked == nil && chip == id, target: drag.target == id, dimmed: refuses(host)) {
            chip = id
            choose(id, spot: nil)
        }
        .modifier(TopologyMenu(host: host, actions: actions, opened: $menu) { focus = .tray })
        .modifier(TopologyGrip(id: host.canForward ? id : nil, drag: drag, move: follow, drop: drop))
        .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(TopologyDrag.space)) } action: {
            drag.chips[id] = $0
            aim()
        }
        .onDisappear { drag.chips[id] = nil }
        .overlay(alignment: .trailing) {
            if host.canForward {
                grip(id, shown: hovered == .host(id) || focus == .tray && clicked == nil && chip == id)
                    .offset(x: (scene.metrics.dot + 2 * scene.metrics.halo) / 2)
            }
        }
        .onHover { hovered = $0 ? .host(id) : hovered == .host(id) ? nil : hovered }
        .padding(.horizontal, settings.theme.spacing(0))
        .onGeometryChange(for: CGFloat.self) { $0.frame(in: .named(Stop.tray)).minX } action: { _ in if chip == id { show(.tray) } }
        .zIndex(hovered == .host(id) || drag.source == id ? 1 : 0)
    }

    private func look(_ link: TopologyLink, chosen: Int?) -> TopologyLines.Look {
        TopologyLines.Look(
            tone: link.tone, direct: link.direct, selected: link.selected, hovered: hovered == .link(link.key),
            dimmed: chosen.map { ![Int(link.ends.from), Int(link.ends.to)].contains($0) } ?? false
        )
    }

    private func refuses(_ host: TopologyHost) -> Bool { drag.source != nil && !host.canForward }

    private func takes(_ id: String) -> Bool {
        (topology.hosts.first { $0.connection == id } ?? topology.idle.first { $0.connection == id })?.canForward == true
    }

    private func start(_ id: String) -> CGPoint? {
        if let index = scene.hosts.firstIndex(of: id) {
            let grip = scene.grip(index)
            return CGPoint(x: drag.graph.minX + grip.x, y: drag.graph.minY + grip.y)
        }
        return drag.chips[id].map { CGPoint(x: $0.maxX, y: $0.midY) }
    }

    private func follow(_ id: String, _ point: CGPoint) {
        drag.move(id, to: point, over: target(point, from: id)) { app.tunnels.dropLabel(id, $0) }
    }

    private func target(_ point: CGPoint, from id: String) -> String? {
        var found: String?
        if drag.area.contains(point), case .host(let index) = scene.item(at: point - drag.graph.origin) {
            found = scene.hosts[Int(index)]
        } else if drag.tray.contains(point) {
            found = drag.chips.first { $0.value.contains(point) }?.key
        }
        return found.flatMap { $0 != id && takes($0) ? $0 : nil }
    }

    private func aim() {
        guard let source = drag.source else { return }
        if takes(source), drag.target.map(takes) != false { follow(source, drag.pointer) } else { drag.end() }
    }

    private func drop(_ id: String, _ point: CGPoint) {
        guard drag.source == id else { return }
        let shown = drag.target
        follow(id, point)
        let target = drag.target
        drag.end()
        if let target, target == shown { app.tunnels.update { $0.openBetween(entry: id, target: target) } }
    }

    private func hover(_ point: CGPoint?) {
        var next = point.flatMap(hit).map(spot)
        if let point, case .host(let id) = hovered, takes(id), let index = scene.hosts.firstIndex(of: id), scene.grips(index, at: point) { next = hovered }
        if next != hovered { hovered = next }
    }

    private func hit(_ point: CGPoint) -> TopologyItem? {
        var above = topology.links.filter(\.selected).map(\.key)
        if case .link(let key) = hovered { above.append(key) }
        return scene.item(at: point, above: above)
    }

    private func spot(_ item: TopologyItem) -> TopologySpot {
        switch item {
        case .host(let index): .host(scene.hosts[Int(index)])
        case .link(let index): .link(scene.links[Int(index)])
        }
    }

    private var shown: TopologySpot? { focus == .graph && clicked == nil ? spot : nil }

    private var item: TopologyItem? {
        switch spot {
        case .host(let id): scene.hosts.firstIndex(of: id).map { .host(index: UInt32($0)) }
        case .link(let key): scene.links.firstIndex(of: key).map { .link(index: UInt32($0)) }
        case nil: nil
        }
    }

    private var connection: String? {
        if case .host(let index) = item { topology.hosts[Int(index)].connection } else { nil }
    }

    private func enter() {
        if focus == .graph, item == nil {
            spot = topology.links.first(where: \.selected).map { .link($0.key) }
                ?? (topology.hosts.firstIndex(where: \.selected) ?? topology.hosts.indices.first).map { .host(scene.hosts[$0]) }
        } else if focus == .tray, !topology.idle.contains(where: { $0.connection == chip }) {
            chip = (topology.idle.first(where: \.selected) ?? topology.idle.first)?.connection
        }
    }

    private func settle() {
        let idle = topology.idle.compactMap(\.connection)
        if focus == .graph, spot != nil, item == nil {
            clicked = nil
            if case .host(let id) = spot, idle.contains(id) {
                chip = id
                focus = .tray
            } else if scene.hosts.isEmpty {
                focus = .tray
            }
        } else if focus == .tray, let chip, !idle.contains(chip) {
            clicked = nil
            if scene.hosts.contains(chip) {
                spot = .host(chip)
                focus = .graph
            } else if idle.isEmpty {
                focus = .graph
            }
        }
        enter()
    }

    private func show(_ stop: Stop?) {
        if let stop, focus == stop, clicked == nil { reveal[stop, default: 0] += 1 }
    }

    private func room(_ item: TopologyItem) -> CGRect { scene.place(item).insetBy(dx: -scene.metrics.margin, dy: -scene.metrics.margin) }

    private func reached(_ act: () -> Void) -> Bool {
        let tray = focus == .tray, area = tray ? drag.tray : drag.area
        let place = tray ? chip.flatMap { drag.chips[$0] }?.insetBy(dx: -settings.theme.spacing(0), dy: 0)
            : item.map { room($0).offsetBy(dx: drag.graph.minX, dy: drag.graph.minY) }
        guard let place else { return false }
        let part = place.intersection(area)
        if part.width + 1 > min(place.width, area.width) && part.height + 1 > min(place.height, area.height) {
            act()
        } else {
            clicked = nil
            show(focus)
        }
        return true
    }

    private func step(_ direction: MoveCommandDirection) {
        clicked = nil
        guard let item else { return enter() }
        let step: TopologyStep? = switch direction {
        case .left: .left
        case .right: .right
        case .up: .up
        case .down: .down
        @unknown default: nil
        }
        if let step, let next = topologyStep(plan: scene.plan, sizes: scene.sizes, at: item, step: step) { spot = spot(next) }
        show(.graph)
    }

    private func walk(_ direction: MoveCommandDirection) {
        clicked = nil
        if let chip, let next = topology.idle.compactMap(\.connection).neighbour(of: chip, moving: direction) { self.chip = next }
        enter()
        show(.tray)
    }

    private func pick() {
        if focus == .tray {
            if let chip { select(chip) }
        } else if case .link(let key) = spot {
            app.tunnels.update { $0.selectLink(key: key) }
        } else if let id = connection {
            select(id)
        }
    }

    private func select(_ id: String) { hosts.selected = hosts.hosts.row(id: id) }

    private func choose(_ id: String, spot: TopologySpot?) {
        let stop: Stop = spot == nil ? .tray : .graph
        clicked = stop
        if let spot { self.spot = spot }
        focus = stop
        select(id)
    }

    private func choose(_ key: TopologyKey) {
        clicked = .graph
        spot = .link(key)
        focus = .graph
        app.tunnels.update { $0.selectLink(key: key) }
    }

    private func tap(_ point: CGPoint) {
        if case .link(let index) = hit(point) { return choose(scene.links[Int(index)]) }
        hosts.selected = nil
        app.tunnels.update { $0.selectLink(key: nil) }
    }

    private func openMenu() {
        menu = focus == .tray ? chip : connection
    }
}

private struct TopologyKeys<Stop: Hashable>: ViewModifier {
    let focus: FocusState<Stop?>.Binding
    let stop: Stop
    let enabled: Bool
    let held: Bool
    let move: (MoveCommandDirection) -> Void
    let pick: () -> Bool
    let menu: () -> Bool

    func body(content: Content) -> some View {
        content
            .background { Color.clear.focusable(enabled, interactions: .edit).focused(focus, equals: stop).focusEffectDisabled() }
            .onMoveCommand { if !held { move($0) } }
            .onKeyPress(keys: [.return, .space], phases: .down) { _ in held || pick() ? .handled : .ignored }
            .onMenuKey { held || menu() }
    }
}

private struct TopologyMenu: ViewModifier {
    let host: TopologyHost
    let actions: HostActions
    @Binding var opened: String?
    let cancel: @MainActor () -> Void

    func body(content: Content) -> some View {
        if let id = host.connection {
            content
                .rokanContextMenu(host.name) { actions.entries(id) }
                .rokanMenu(host.name, isPresented: Binding { opened == id } set: { if !$0 { opened = nil } }, cancel: cancel) { actions.entries(id) }
        } else {
            content
        }
    }
}

private struct TopologyGround: View {
    let step: CGFloat
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let radius = CGFloat(theme.metrics.scale)
        let color = Color(nsColor: theme.nsColor(.separator).withAlphaComponent(0.07))
        Canvas { context, size in
            let dots = Path { path in
                for x in stride(from: step / 2, to: size.width, by: step) {
                    for y in stride(from: step / 2, to: size.height, by: step) {
                        path.addEllipse(in: CGRect(x: x - radius, y: y - radius, width: 2 * radius, height: 2 * radius))
                    }
                }
            }
            context.fill(dots, with: .color(color))
        }
        .background(theme.color(.background))
        .accessibilityHidden(true)
    }
}

private extension CGPoint {
    static func - (a: CGPoint, b: CGPoint) -> CGPoint { CGPoint(x: a.x - b.x, y: a.y - b.y) }
}
