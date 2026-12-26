// System notification adapter for host launches only. Check Rust's current lock state at foreground
// presentation because a queued notice can outlive the unlocked state. Only the placeholder may pass then.
// shortcut: the centre removes asynchronously with no completion, so the clear on quit can miss a removal or an add
// already sent; the clear at the next launch removes those, until quitting waits for the centre.
import RokanKit
import UserNotifications

final class UserNoticeCenter: NSObject, NoticeCenter, UNUserNotificationCenterDelegate {
    private let locked: @MainActor @Sendable () -> Bool
    private let open: @MainActor @Sendable (String) -> Void

    @MainActor init(locked: @escaping @MainActor @Sendable () -> Bool, open: @escaping @MainActor @Sendable (String) -> Void) {
        self.locked = locked
        self.open = open
        super.init()
        UNUserNotificationCenter.current().delegate = self
    }

    @MainActor func authorized() async -> Bool {
        (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) == true
    }

    @MainActor func add(id: String, title: String, subtitle: String, body: String) async {
        let content = UNMutableNotificationContent()
        content.title = title
        content.subtitle = subtitle
        content.body = body
        content.sound = .default
        try? await UNUserNotificationCenter.current().add(UNNotificationRequest(identifier: id, content: content, trigger: nil))
    }

    @MainActor func remove(_ ids: [String]) {
        let center = UNUserNotificationCenter.current()
        center.removeDeliveredNotifications(withIdentifiers: ids)
        center.removePendingNotificationRequests(withIdentifiers: ids)
    }

    @MainActor func removeAll() {
        let center = UNUserNotificationCenter.current()
        center.removeAllDeliveredNotifications()
        center.removeAllPendingNotificationRequests()
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
        if notification.request.identifier != Notifications.placeholder, await locked() { return [] }
        return [.banner, .list, .sound]
    }

    func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
        guard response.actionIdentifier == UNNotificationDefaultActionIdentifier else { return }
        let id = response.notification.request.identifier
        await open(id)
    }
}
