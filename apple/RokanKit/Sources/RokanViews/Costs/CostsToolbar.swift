// The title, what needs action and the ways to add a record. A page that could not be read offers none of them.
import RokanCore
import RokanKit
import SwiftUI

struct CostsToolbar: View {
    let measured: @MainActor (CGFloat) -> Void
    @Environment(CostsStore.self) private var costs
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        row.background {
            row.fixedSize().hidden().onGeometryChange(for: CGFloat.self) { $0.size.width } action: { measured($0) }
        }
    }

    private var row: some View {
        let theme = settings.theme
        let snapshot = costs.snapshot
        let records = snapshot.loaded && snapshot.scope != .unrecorded
        return HStack(spacing: theme.spacing(2)) {
            Text(snapshot.title)
                .font(Font(theme.font(.title)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .rokanTooltip(snapshot.title, when: .truncated)
                .frame(maxWidth: 8 * theme.spacing(6), alignment: .leading)
                .fixedSize(horizontal: true, vertical: false)
                .accessibilityIdentifier("costs-title")
            if records, snapshot.total > 0 {
                SegControl(labelID: "ui-panel-filter", choices: [
                    Choice(value: false, title: L("costs-scope-all"), identifier: "costs-show-all", detail: "\(snapshot.total)"),
                    Choice(value: true, title: L("ui-costs-todo"), identifier: "costs-show-todo", detail: "\(snapshot.todo)"),
                ], selected: snapshot.todoOnly) { on in costs.update { $0.setTodo(on: on) } }
                .fixedSize()
            }
            Spacer(minLength: 0)
            if records {
                RokanMenu(title: L("ui-fw-add")) {
                    MenuEntry(title: L("ui-costs-add-host"), icon: .hardDrives, identifier: "costs-add-host") {
                        costs.update { $0.openForm(start: .host(connection: nil)) }
                    }
                    MenuEntry(title: L("ui-costs-add-domains"), icon: .globe, identifier: "costs-add-domains") {
                        costs.update { $0.openForm(start: .domains) }
                    }
                } label: {
                    HStack(spacing: theme.spacing(1)) {
                        Label(L("ui-fw-add"), icon: .plus)
                        Image(icon: .caretDown).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                    }
                    .modifier(ButtonFace(kind: .secondary, pressed: false))
                }
                .fixedSize()
                .accessibilityLabel(L("ui-fw-add"))
                .accessibilityIdentifier("costs-add")
                if snapshot.total > 0 {
                    IconButton(symbol: .arrowClockwise, label: L("ui-costs-look-up-all"), animateIcon: true, action: { costs.update { $0.lookUpAll() } },
                               identifier: "costs-look-up-all")
                        .opacity(snapshot.refreshing ? 0 : 1)
                        .overlay { if snapshot.refreshing { Spinner() } }
                        .disabled(snapshot.refreshing)
                }
            }
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
    }
}
