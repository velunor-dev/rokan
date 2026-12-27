// Register after the stores. Edit alerts must reach the queue before a completed
// batch on the same bridge turn. Post replacements before withdrawing absent IDs.
import RokanCore

@MainActor public struct NoticePoster {
    private let app: RokanCore.App
    private let post: (SystemNotice) -> Void
    private let withdraw: ([String]) -> Void

    public init(app: RokanCore.App, post: @escaping (SystemNotice) -> Void, withdraw: @escaping ([String]) -> Void) {
        self.app = app
        self.post = post
        self.withdraw = withdraw
    }

    public func watch(_ bridge: Bridge, transfersShown: @escaping @MainActor () -> Bool) {
        bridge.on(.sessions) { update(.session) }
        bridge.on(.transfers) {
            update(.transfer)
            update(.batch, shown: transfersShown())
        }
        bridge.on(.certAlerts) { update(.cert) }
        bridge.on(.monitor) { update(.monitor) }
        bridge.on(.costs) { update(.cost) }
    }

    public func update(_ source: NoticeSource, shown: Bool = false) {
        let diff = app.noticeDiff(source: source, shown: shown)
        for notice in diff.post { post(notice) }
        if !diff.withdraw.isEmpty { withdraw(diff.withdraw) }
    }
}
