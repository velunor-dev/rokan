// What a record offers, for its row and its detail. The core decides whether it can be renewed or looked up and words the
// question before a deletion.
import AppKit
import RokanCore
import RokanKit

extension CostTone {
    var color: ThemeColorName {
        switch self {
        case .plain: .text
        case .muted: .textTertiary
        case .warning: .statusWarn
        case .alert: .textAlert
        }
    }
}

extension CostKind {
    var icon: Icon { self == .host ? .hardDrives : .globe }
}

@MainActor struct CostActions {
    let costs: CostsStore
    let status: PickStatus
    let confirmer: any Confirmer

    func perform(_ action: CostAction, _ id: String) {
        costs.update { action == .renew ? $0.openForm(start: .renew(id: id)) : $0.lookUp(id: id) }
    }

    func edit(_ id: String) {
        costs.update { $0.openForm(start: .edit(id: id)) }
    }

    func delete(_ id: String) {
        guard let deletion = costs.deletion(id) else { return }
        let confirmation = Confirmation(
            title: deletion.title, message: deletion.text, action: L("ui-delete"), cancel: L("ui-cancel"), identifier: "cost-delete"
        )
        Task {
            guard await confirmer.confirm(confirmation) else { return }
            let pick = status.start()
            status.finish(pick, error: await costs.delete(id).message)
        }
    }

    func fill(_ menu: NSMenu, id: String, actions: [CostAction]) {
        menu.removeAllItems()
        menu.autoenablesItems = false
        for action in actions {
            menu.addItem(ActionItem(L(action == .renew ? "ui-costs-renew" : "ui-costs-look-up"), icon: action.icon, identifier: "cost-\(action.name)") {
                perform(action, id)
            })
        }
        menu.addItem(ActionItem(L("ui-costs-edit"), icon: .pencilSimple, identifier: "cost-edit") { edit(id) })
        menu.addItem(.separator())
        let delete = ActionItem(L("ui-costs-delete"), icon: .trash, identifier: "cost-delete") { self.delete(id) }
        delete.danger = true
        menu.addItem(delete)
    }

    func menu(_ id: String, actions: [CostAction]) -> NSMenu {
        let menu = NSMenu(title: L("ui-costs-more"))
        fill(menu, id: id, actions: actions)
        return menu
    }
}

extension CostAction {
    var icon: Icon { self == .renew ? .check : .arrowClockwise }
    var name: String { self == .renew ? "renew" : "look-up" }
}
