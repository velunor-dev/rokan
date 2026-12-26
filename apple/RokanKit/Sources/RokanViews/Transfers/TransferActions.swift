// Transfer actions shared by both listings and the detail. Bind the row ID and requested action when rendering.
// Recheck the current row's Rust actions on activation because a menu or press can outlive a state change.
// Disable AppKit auto-enabling and keep Remove and Copy Remote Path out of the keyboard primary action.
import AppKit
import RokanCore
import RokanKit

@MainActor struct TransferActions {
    let store: TransfersStore
    let status: PickStatus
    let revealer: any Revealer
    let pasteboard: any RokanKit.Pasteboard

    func perform(_ action: TransferAction, row: String) {
        guard store.row(row)?.actions.contains(action) == true else { return }
        switch action {
        case .resolve: store.showConflict(for: row)
        case .pause: store.pause(row)
        case .resume: store.resume(row)
        case .prioritize: store.prioritize(row)
        case .remove: store.remove(row)
        case .retry:
            let pick = status.start()
            status.finish(pick, error: store.retry(row).message)
        case .reveal: revealer.reveal(store.localPath(row))
        case .copyRemotePath: pasteboard.copy(store.remotePath(row))
        }
    }

    static func buttons(_ row: TransferRow) -> [TransferAction] {
        row.state == .done ? [] : row.actions.filter { $0 != .copyRemotePath }
    }

    func menu(for row: TransferRow) -> NSMenu {
        let menu = NSMenu(title: L("ui-nav-transfers"))
        menu.autoenablesItems = false
        for action in row.actions {
            let (title, identifier, icon) = Self.label(action)
            let pick = TransferMenuPick(actions: self, action: action, row: row.id)
            let item = ActionItem(title, icon: icon, action: #selector(TransferMenuPick.choose(_:)))
            item.danger = action == .remove
            item.target = pick
            item.representedObject = pick
            item.identifier = NSUserInterfaceItemIdentifier("transfers-menu-\(identifier)")
            menu.addItem(item)
        }
        return menu
    }

    static func label(_ action: TransferAction) -> (title: String, identifier: String, icon: Icon) {
        switch action {
        case .resolve: (L("ui-transfers-resolve"), "resolve", .warning)
        case .pause: (L("ui-transfers-action-pause"), "pause", .pause)
        case .resume: (L("ui-transfers-action-resume"), "resume", .play)
        case .prioritize: (L("ui-transfers-action-prioritize"), "prioritize", .arrowLineUp)
        case .retry: (L("ui-transfers-action-retry"), "retry", .arrowClockwise)
        case .remove: (L("ui-transfers-action-remove"), "remove", .x)
        case .reveal: (L("ui-transfers-action-reveal"), "reveal", .folder)
        case .copyRemotePath: (L("ui-transfers-action-copy-path"), "copy-path", .copy)
        }
    }
}

@MainActor final class TransferMenuPick: NSObject {
    let actions: TransferActions
    let action: TransferAction
    let row: String

    init(actions: TransferActions, action: TransferAction, row: String) {
        self.actions = actions
        self.action = action
        self.row = row
    }

    @objc func choose(_ sender: Any?) {
        actions.perform(action, row: row)
    }
}
