import RokanCore
import RokanKit
import SwiftUI

struct QuickMenu: View {
    let groups: [QuickGroup]
    let choose: (QuickCommand) -> Void
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app

    var body: some View {
        RokanMenu(title: L("ui-quick"), indicator: true) {
            for group in groups {
                MenuEntry.header(group.title)
                for item in group.items {
                    MenuEntry(title: "\(item.name)   \(item.command)", icon: .lightning, hint: item.command) { choose(item) }
                }
            }
            MenuEntry.separator
            MenuEntry(title: L("ui-quick-manage"), icon: .gear) { window.openQuickCommands(app: app) }
        } label: {
            Label(L("ui-quick"), icon: .lightning)
        }
        .fixedSize()
        .modifier(ButtonFace(kind: .secondary, size: .compact, pressed: false))
        .accessibilityIdentifier("ui-quick")
    }
}
