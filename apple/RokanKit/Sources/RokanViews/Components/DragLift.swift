// Keep layout frames outside the visual offsets. Cross a neighbour's midpoint with the leading edge
// of travel, so a short heading and an expanded detail can trade places. Escape is intercepted only
// during a lift because a chooser can have a cancel equivalent even without keyboard focus. Other mouse buttons do nothing
// meanwhile: SwiftUI takes the release of any button for the end of the drag.
import AppKit
import RokanKit
import SwiftUI

enum DragRole {
    case fixed, attached
}

struct DragSlots: Equatable {
    var roles: [Int: DragRole] = [:]

    func neighbour(_ index: Int, step: Int) -> Int? {
        var next = index + step
        while roles[next] == .attached { next += step }
        return roles[next] == nil ? next : nil
    }

    func frame(_ index: Int, in frames: [Int: CGRect]) -> CGRect? {
        guard roles[index] == nil, var row = frames[index] else { return nil }
        var next = index + 1
        while roles[next] == .attached, let extra = frames[next] {
            row = row.union(extra)
            next += 1
        }
        return row
    }
}

struct DragLift {
    private(set) var source: Int?
    private(set) var target: Int?
    private var cancelled = false
    private var slots = DragSlots()
    private var initialTop: CGFloat = 0
    private(set) var translation: CGFloat = 0
    private var delta: CGFloat = 0
    private var pitch: CGFloat = 0
    private(set) var slot: CGFloat = 0

    mutating func update(_ index: Int, delta translation: CGFloat, frames: [Int: CGRect], threshold: CGFloat, slots: DragSlots = DragSlots()) {
        guard !cancelled, source != nil || abs(translation) >= threshold, let row = slots.frame(index, in: frames) else { return }
        if source == nil { initialTop = row.minY }
        source = index
        self.slots = slots
        self.translation = translation
        delta = translation + initialTop - row.minY
        let step = delta < 0 ? -1 : 1
        var next = index
        var destination = row
        while let candidate = slots.neighbour(next, step: step), let neighbour = slots.frame(candidate, in: frames),
              delta < 0 ? row.minY + delta <= neighbour.midY : row.maxY + delta >= neighbour.midY {
            next = candidate
            destination = neighbour
        }
        target = next
        slot = next > index ? destination.maxY - row.maxY : destination.minY - row.minY
        pitch = row.height
        if let other = slots.neighbour(index, step: step), let adjacent = slots.frame(other, in: frames) {
            pitch += delta < 0 ? row.minY - adjacent.maxY : adjacent.minY - row.maxY
        }
    }

    func shift(_ index: Int) -> CGFloat {
        guard let source, let target else { return 0 }
        if index == source { return delta }
        var anchor = index
        while slots.roles[anchor] == .attached { anchor -= 1 }
        if anchor == source { return slot }
        if source < anchor && anchor <= target { return -pitch }
        if target <= anchor && anchor < source { return pitch }
        return 0
    }

    mutating func cancel() {
        self = Self()
        cancelled = true
    }

    mutating func drop() -> (Int, Int)? {
        defer { self = Self() }
        guard let source, let target, source != target else { return nil }
        return (source, target)
    }
}

extension NSEvent {
    static func holdDrag(in window: NSWindow? = nil, cancel: @escaping @MainActor () -> Void) -> Any? {
        addLocalMonitorForEvents(matching: [.keyDown, .leftMouseDown, .rightMouseDown, .rightMouseUp, .otherMouseDown, .otherMouseUp]) { [weak window] event in
            if let window, event.window !== window { return event }
            if event.type == .keyDown {
                guard event.keyCode == 53 else { return event }
                MainActor.assumeIsolated { cancel() }
            }
            return nil
        }
    }
}

private struct RowFrame: Equatable {
    let index: Int
    let rect: CGRect
}

struct DragRows<Item, ID: Hashable, Row: View>: View {
    let items: [Item]
    let id: KeyPath<Item, ID>
    var enabled = true
    var slots = DragSlots()
    var preview: ((Int, Int) -> Void)?
    let move: (Int, Int) -> Void
    @ViewBuilder let row: (Int, Item) -> Row
    @Environment(SettingsStore.self) private var settings
    @ControlMotion private var motion
    @State private var frames = [Int: CGRect]()
    @State private var drag = DragLift()

    var body: some View {
        let theme = settings.theme
        let ids = items.map { $0[keyPath: id] }
        ForEach(Array(ids.enumerated()), id: \.element) { index, _ in
            let lifted = drag.source == index
            let shape = RoundedRectangle(cornerRadius: lifted ? CGFloat(theme.metrics.radius) : 0)
            let elevation = theme.elevation.drag
            row(index, items[index])
                .environment(\.rowMove, enabled && slots.roles[index] == nil ? handle(index) : nil)
                .clipShape(shape)
                .background {
                    if lifted {
                        shape.fill(theme.color(.panelRaised))
                            .elevated(elevation, theme: theme)
                    }
                }
                .overlay { if lifted { shape.strokeBorder(theme.edge(elevation)).allowsHitTesting(false) } }
                .offset(y: drag.shift(index))
                .animation(drag.source == nil || lifted ? nil : motion.enter(motion.tokens.row), value: drag.target)
                .background {
                    if lifted {
                        shape.fill(theme.color(.selectionRow).opacity(0.5)).offset(y: drag.slot).allowsHitTesting(false)
                    }
                }
                .zIndex(lifted ? 1 : 0)
                .onGeometryChange(for: RowFrame.self) { RowFrame(index: index, rect: $0.frame(in: .global)) } action: { frames[index] = $0.rect }
        }
        .onChange(of: frames) {
            if let source = drag.source { handle(source).update(drag.translation) }
        }
        .onChange(of: ids) {
            frames = frames.filter { items.indices.contains($0.key) }
            if drag.source != nil { drag.cancel() }
        }
    }

    private func handle(_ index: Int) -> RowMove {
        let threshold = CGFloat(motion.tokens.dragThreshold)
        return RowMove(threshold: threshold, update: { delta in
            let previous = drag.target
            drag.update(index, delta: delta, frames: frames, threshold: threshold, slots: slots)
            if let target = drag.target, previous != target { preview?(index, target) }
        }, finish: { cancel in
            if cancel { drag.cancel() }
            preview?(index, index)
            if !cancel, let (from, to) = drag.drop() { move(from, to) }
        }, reset: {
            drag = DragLift()
            preview?(index, index)
        }, step: { offset in
            if let next = slots.neighbour(index, step: offset), items.indices.contains(next) { move(index, next) }
        })
    }
}

private struct RowMove {
    let threshold: CGFloat
    let update: (CGFloat) -> Void
    let finish: (Bool) -> Void
    let reset: () -> Void
    let step: (Int) -> Void
}

private extension EnvironmentValues {
    @Entry var rowMove: RowMove? = nil
}

struct MovableHeading: ViewModifier {
    @Environment(\.rowMove) private var move
    @ControlMotion private var motion
    @GestureState private var dragging = false
    @State private var monitor: Any?

    func body(content: Content) -> some View {
        if let move {
            content
                .contentShape(Rectangle())
                .simultaneousGesture(
                    DragGesture(minimumDistance: move.threshold, coordinateSpace: .global)
                        .updating($dragging) { _, value, _ in value = true }
                        .onChanged { value in
                            if monitor == nil {
                                monitor = NSEvent.holdDrag { move.finish(true) }
                            }
                            move.update(value.translation.height)
                        }
                        .onEnded { value in
                            move.update(value.translation.height)
                            move.finish(false)
                        }
                )
                .background {
                    if dragging {
                        Color.clear.onReceive(NotificationCenter.default.publisher(for: NSWindow.didResizeNotification, object: NSApp.keyWindow)) { _ in
                            move.finish(true)
                        }
                    }
                }
                .onChange(of: dragging) { if !dragging { clear(move) } }
                .onChange(of: motion.policy) { if dragging { move.finish(true) } }
                .onDisappear { clear(move) }
                .onKeyPress(keys: [.upArrow, .downArrow]) { press in
                    guard press.modifiers.contains(.option) else { return .ignored }
                    move.step(press.key == .upArrow ? -1 : 1)
                    return .handled
                }
                .accessibilityAction(named: Text(L("ui-move-up"))) { move.step(-1) }
                .accessibilityAction(named: Text(L("ui-move-down"))) { move.step(1) }
        } else {
            content
        }
    }

    private func clear(_ move: RowMove) {
        if let monitor {
            NSEvent.removeMonitor(monitor)
            self.monitor = nil
            move.reset()
        }
    }
}
