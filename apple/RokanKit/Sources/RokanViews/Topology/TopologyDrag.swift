// A forward being drawn from one host to another. It is told by the connection of its start, and ends with Escape, with the
// view that it started from, when the window loses the keys, or when the caller says so. The gesture itself cannot be ended,
// so what it still reports is ignored until the next one begins. Only the layer that draws the line reads the pointer. The
// layer also holds back the other mouse buttons while it is there, in its own window.
//
// The places are those of the graph, of the chips and of what is visible of both, within the view that has the coordinate
// space. They change with the scrolling and are only read by a drag or a key, so nothing is drawn again for them.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class TopologyDrag {
    nonisolated static let space = "topology"

    private(set) var source: String?
    private(set) var target: String?
    private(set) var pointer = CGPoint.zero
    private(set) var label = ""
    @ObservationIgnored var graph = CGRect.zero
    @ObservationIgnored var area = CGRect.zero
    @ObservationIgnored var tray = CGRect.zero
    @ObservationIgnored var chips: [String: CGRect] = [:]

    func begin(_ id: String) {
        end()
        source = id
    }

    func move(_ id: String, to point: CGPoint, over target: String?, label: (String) -> String) {
        guard source == id else { return }
        pointer = point
        guard target != self.target else { return }
        self.target = target
        self.label = target.map(label) ?? ""
    }

    func end() {
        (source, target) = (nil, nil)
    }
}

struct TopologyGrip: ViewModifier {
    let id: String?
    let drag: TopologyDrag
    let move: (String, CGPoint) -> Void
    let drop: (String, CGPoint) -> Void
    @Environment(SettingsStore.self) private var settings
    @GestureState private var dragging = false
    @State private var started = false

    func body(content: Content) -> some View {
        if let id {
            content
                .highPriorityGesture(
                    DragGesture(minimumDistance: CGFloat(settings.theme.motion.dragThreshold), coordinateSpace: .named(TopologyDrag.space))
                        .updating($dragging) { _, dragging, _ in dragging = true }
                        .onChanged { value in
                            if !started {
                                started = true
                                drag.begin(id)
                            }
                            move(id, value.location)
                        }
                        .onEnded { value in
                            started = false
                            drop(id, value.location)
                        }
                )
                .onChange(of: dragging) { if !dragging { stop() } }
                .onDisappear(perform: stop)
        } else {
            content
        }
    }

    private func stop() {
        guard started else { return }
        started = false
        drag.end()
    }
}

struct TopologyDragLayer: View {
    let drag: TopologyDrag
    let metrics: TopologyMetrics
    let start: (String) -> CGPoint?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let end = drag.pointer, start = drag.source.flatMap(start) ?? end
        let pull = max(abs(end.x - start.x) * 0.55, 2 * metrics.dot)
        Path { path in
            path.move(to: start)
            path.addCurve(to: end, control1: CGPoint(x: start.x + pull, y: start.y), control2: CGPoint(x: end.x - pull, y: end.y))
        }
        .stroke(theme.color(.textEmphasis), style: TopologyInk(theme).stroke(direct: false, strong: true))
        .overlay { TopologyDot(metrics: metrics).position(start) }
        .overlay {
            if drag.target != nil {
                TipPlace(point: end, gap: theme.spacing(1), below: true) { Text(verbatim: drag.label).modifier(TipFace()) }
            }
        }
        .background { TopologyDragHold(cancel: drag.end) }
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }
}

struct TopologyDragHold: NSViewRepresentable {
    let cancel: @MainActor () -> Void

    final class Hold: NSView {
        var cancel: (@MainActor () -> Void)?
        private var monitor: Any?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            NotificationCenter.default.removeObserver(self)
            monitor = window.flatMap { window in
                NotificationCenter.default.addObserver(self, selector: #selector(end), name: NSWindow.didResignKeyNotification, object: window)
                return NSEvent.holdDrag(in: window) { [weak self] in self?.end() }
            }
        }

        @objc private func end() { cancel?() }
    }

    func makeNSView(context: Context) -> Hold { Hold() }
    func updateNSView(_ view: Hold, context: Context) { view.cancel = cancel }
}
