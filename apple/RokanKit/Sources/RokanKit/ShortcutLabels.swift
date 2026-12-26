// Label IDs for shortcut actions; menus and the settings page take their titles through L(action.labelID).
import RokanCore

extension ShortcutAction {
    @MainActor private static var ids: [ShortcutAction: String] = [:]

    @MainActor public var labelID: String {
        if let id = Self.ids[self] { return id }
        let id = shortcutLabelId(action: self)
        Self.ids[self] = id
        return id
    }
}
