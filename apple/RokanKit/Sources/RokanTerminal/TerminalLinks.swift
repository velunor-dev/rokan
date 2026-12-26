// Terminal link activation follows Rust's policy. For links requiring confirmation, check the lock before
// showing the URL and again before opening it. ModalSheets cancels an outstanding question on lock.
// Tests replace both the confirmation and URL opener.
import AppKit
import RokanCore
import RokanKit

@MainActor public enum TerminalLinks {
    public static var open: @MainActor (URL) -> Void = { NSWorkspace.shared.open($0) }
    public static var confirm: @MainActor (String, NSWindow?) async -> Bool = { url, window in
        await AlertConfirmer { window }.confirm(
            Confirmation(
                title: L("ui-link-confirm-title"), message: url, action: L("ui-link-open"), cancel: L("ui-cancel"), identifier: "link"
            )
        )
    }

    public static func handle(_ uri: String, window: NSWindow?, locked: @escaping @MainActor () -> Bool) {
        switch linkPolicy(url: uri) {
        case .open(let url):
            URL(string: url).map(open)
        case .confirm(let url, _):
            Task {
                guard !locked() else { return }
                if await confirm(url, window), !locked(), let target = URL(string: url) { open(target) }
            }
        case .refuse:
            break
        }
    }
}
