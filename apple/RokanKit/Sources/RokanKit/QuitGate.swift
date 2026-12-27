// AppKit needs a synchronous reply before the import or confirmation can finish.
// Holding the presentation may raise the window and change the language. Ask Rust for
// current wording after that transition and release the hold before replying.
// A document may change while the question is up, so a yes is asked of Rust again before quitting.
import RokanCore

@MainActor public final class QuitGate {
    private let tray: TrayStore
    private let confirmer: any Confirmer
    public var pending: Bool { tray.snapshot.quitPending }
    public var hold: @MainActor (Bool) -> Void = { _ in }

    public init(tray: TrayStore, confirmer: any Confirmer) {
        self.tray = tray
        self.confirmer = confirmer
    }

    public func request(settle: (@MainActor () async -> Void)?, done: @escaping @MainActor (Bool) -> Void) -> QuitStep {
        let step = tray.model.requestQuit(settling: settle != nil)
        switch step {
        case .go, .refuse: break
        case .wait, .ask:
            tray.refresh()
            Task {
                await settle?()
                var next = step == .wait ? tray.model.afterSettle() : step
                while await present(next, identifier: "quit-busy") {
                    next = tray.model.requestQuit(settling: false)
                    if next == .go { return done(true) }
                }
                done(false)
            }
        }
        return step
    }

    public func relaunch(install: @escaping @MainActor () -> Void) -> Bool {
        let step = tray.model.requestRelaunch()
        switch step {
        case .go: return false
        case .refuse: return true
        case .wait, .ask:
            tray.refresh()
            Task {
                if await present(step, identifier: "update-relaunch") { install() }
            }
            return true
        }
    }

    private func present(_ step: QuitStep, identifier: String) async -> Bool {
        defer { tray.refresh() }
        guard case .ask = step else { return step == .go }
        hold(true)
        let current = tray.model.afterSettle()
        guard case .ask(let text) = current else {
            hold(false)
            return current == .go
        }
        let yes = await confirmer.confirm(Confirmation(
            title: text.title, message: text.message, action: text.action, cancel: L("ui-cancel"), identifier: identifier
        ))
        hold(false)
        tray.model.answerQuit(yes: yes)
        return yes
    }
}
