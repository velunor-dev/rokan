// Sample dock panels for mock launches outside screenshot mode. Keep the bottom summary in sync with
// scripts/check-release.sh and longer than 15 UTF-8 bytes. Swift can inline shorter strings into optimized
// code, hiding them from the Release binary scan.
#if ROKAN_MOCK
import RokanCore
import RokanViews
import SwiftUI

@MainActor enum Samples {
    static let panels = [
        Panel(id: "sample-bottom", title: "Sample 1", icon: .selection, dock: .bottom, summary: "Sample summary for mock runs") {
            body("Sample 1")
        },
        Panel(id: "sample-trailing", title: "Sample 2", icon: .selection, dock: .trailing) { body("Sample 2") },
    ]

    private static func body(_ title: String) -> AnyView {
        AnyView(Text(verbatim: title).frame(maxWidth: .infinity, maxHeight: .infinity))
    }
}
#endif
