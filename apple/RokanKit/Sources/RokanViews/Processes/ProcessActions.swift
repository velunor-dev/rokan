// Process actions bind the displayed row ID and requested signal at menu creation. Serialize from selection
// through confirmation and reply. After confirmation recheck panel ownership, connection, row visibility and
// Rust's current menu before sending. Never retry an uncertain signal. Report the result only to the same watch.
import AppKit
import Foundation
import RokanCore
import RokanKit

@MainActor struct ProcessActions {
    let store: ProcessesStore
    let window: WindowState
    let confirmer: any Confirmer

    func menu(for id: String, owner: String) -> NSMenu? {
        let offered = store.menu(id)
        guard !offered.isEmpty else { return nil }
        let menu = NSMenu(title: L("ui-panel-processes"))
        menu.autoenablesItems = false
        for action in offered {
            let pick = ProcessMenuPick(actions: self, action: action, id: id, owner: owner)
            let item = ActionItem(processLabel(action: action), icon: processActionIcon(action: action), action: #selector(ProcessMenuPick.choose(_:)))
            item.danger = processActionDestructive(action: action)
            item.hint = L(action == .end ? "ui-tip-proc-end" : "ui-tip-proc-kill")
            item.target = pick
            item.representedObject = pick
            menu.addItem(item)
        }
        return menu
    }

    @discardableResult func perform(_ action: ProcessAction, on id: String, owner: String) -> Task<Void, Never>? {
        guard !window.processesPending, store.owns(owner), store.contains(id) else { return nil }
        let connection = store.snapshot.connection
        let status = window.processesStatus
        let pick = status.start()
        guard let wording = store.confirmation(id, action) else { return nil }
        let name = action == .end ? "end" : "kill"
        let confirmation = Confirmation(
            title: wording.title, message: wording.message, action: processLabel(action: action), cancel: L("ui-cancel"), identifier: "processes-\(name)"
        )
        let (store, window, confirmer) = (store, window, confirmer)
        window.processesPending = true
        return Task {
            defer { window.processesPending = false }
            let current = { store.owns(owner) && store.snapshot.connection == connection }
            guard await confirmer.confirm(confirmation), current(), store.contains(id),
                store.menu(id).contains(action)
            else { return }
            let result = await store.signal(id, action)
            guard current() else { return }
            switch result {
            case .failure(let error): status.finish(pick, error: error.message)
            case .success(let outcome): status.finish(pick, error: processNotice(result: outcome))
            }
        }
    }
}

@MainActor final class ProcessMenuPick: NSObject {
    let actions: ProcessActions
    let action: ProcessAction
    let id: String
    let owner: String

    init(actions: ProcessActions, action: ProcessAction, id: String, owner: String) {
        self.actions = actions
        self.action = action
        self.id = id
        self.owner = owner
    }

    @objc func choose(_ sender: Any?) {
        actions.perform(action, on: id, owner: owner)
    }
}
