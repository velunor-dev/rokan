// NSDraggingInfo stand-in over a pasteboard named for the test (released by the test when it ends), so drop tests start
// no system drag and never touch the drag pasteboard. Shared by the package tests and, by path, the app-hosted RokanTests
// target, so it imports only AppKit.
import AppKit

@MainActor final class DragInfo: NSObject, NSDraggingInfo {
    let draggingPasteboard = NSPasteboard(name: .init("rokan-test-\(UUID().uuidString)"))
    var draggingSource: Any?
    var draggingSourceOperationMask: NSDragOperation = .copy
    var draggingFormation: NSDraggingFormation = .default
    var animatesToDestination = false
    var numberOfValidItemsForDrop = 0
    let draggingDestinationWindow: NSWindow? = nil
    let draggingLocation = NSPoint.zero
    let draggedImageLocation = NSPoint.zero
    let draggingSequenceNumber = 1
    let springLoadingHighlight: NSSpringLoadingHighlight = .none
    nonisolated var draggedImage: NSImage? { nil }

    init(_ objects: [any NSPasteboardWriting]) {
        super.init()
        draggingPasteboard.clearContents()
        draggingPasteboard.writeObjects(objects)
    }

    func slideDraggedImage(to screenPoint: NSPoint) {}
    func enumerateDraggingItems(
        options enumOpts: NSDraggingItemEnumerationOptions = [], for view: NSView?, classes classArray: [AnyClass],
        searchOptions: [NSPasteboard.ReadingOptionKey: Any] = [:], using block: (NSDraggingItem, Int, UnsafeMutablePointer<ObjCBool>) -> Void
    ) {}
    func resetSpringLoading() {}
}
