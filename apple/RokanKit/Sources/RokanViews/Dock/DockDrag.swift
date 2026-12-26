// Window-scoped panel drag. Locations use the originating DockArea's "dock-area" coordinate space.
import CoreGraphics

struct DockDrag: Equatable {
    let page: String
    let panel: String
    var location: CGPoint
}
