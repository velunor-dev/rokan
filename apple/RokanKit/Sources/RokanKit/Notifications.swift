// Serial delivery to an injected notification centre. After authorization, require the latest wanted serial
// for that ID so a withdrawn or replaced notice cannot reappear. IDs restart each launch. Clear synchronously
// at launch and quit because queued work may never run at shutdown.
//
// Read Rust's live lock state at submission and delivery. Either check forces one shared placeholder without
// identifying content. On lock remove everything immediately and again in queue order to catch in-flight adds.
// Remove the placeholder on the last withdrawal or unlock without replaying hidden notices.
import Foundation
import RokanCore

public protocol NoticeCenter: Sendable {
    @MainActor func authorized() async -> Bool
    @MainActor func add(id: String, title: String, subtitle: String, body: String) async
    @MainActor func remove(_ ids: [String])
    @MainActor func removeAll()
}

@MainActor public final class Notifications {
    nonisolated public static let placeholder = "rokan-locked"
    private let center: any NoticeCenter
    private let app: RokanCore.App
    private var last: Task<Void, Never>?

    public init(center: any NoticeCenter, app: RokanCore.App) {
        self.center = center
        self.app = app
    }

    public static let cloudID = "rokan-cloud-backup"
    public static let transferID = "transfers-done"

    public func updateCloud(defaults: UserDefaults) {
        let key = "cloud.notifiedReason"
        let sent = defaults.stringArray(forKey: key) ?? []
        switch app.cloudNotice(sent: sent) {
        case .keep: break
        case .clear(let remove):
            defaults.removeObject(forKey: key)
            if remove { withdraw([Self.cloudID]) }
        case .post(let code, let notice):
            defaults.set(sent + [code], forKey: key)
            post(notice)
        }
    }

    public func post(_ notice: SystemNotice) {
        let hidden = app.submitNotice(id: notice.id, serial: notice.serial)
        enqueue { [weak self] center in
            guard let self, await center.authorized() else { return }
            switch app.noticeDelivery(id: notice.id, serial: notice.serial, hiddenAtSubmit: hidden) {
            case .skip: return
            case .placeholder: await addPlaceholder()
            case .show:
                await center.add(id: notice.id, title: notice.title, subtitle: notice.subtitle, body: notice.body)
            }
        }
    }

    public func withdraw(_ ids: [String]) {
        let gone = app.withdrawNotices(ids: ids) ? ids + [Self.placeholder] : ids
        enqueue { $0.remove(gone) }
    }

    public func unlock() {
        enqueue { $0.remove([Self.placeholder]) }
    }

    public func lock() {
        center.removeAll()
        enqueue { [weak self] center in
            center.removeAll()
            guard let self, self.app.hasNotices() else { return }
            await self.addPlaceholder()
        }
    }

    public func clear() {
        app.clearNotices()
        center.removeAll()
    }

    private func addPlaceholder() async {
        await center.add(id: Self.placeholder, title: L("ui-notice-locked-title"), subtitle: "", body: L("ui-notice-locked-body"))
    }

    private func enqueue(_ step: @escaping @MainActor (any NoticeCenter) async -> Void) {
        let (previous, center) = (last, center)
        last = Task {
            await previous?.value
            await step(center)
        }
    }
}
