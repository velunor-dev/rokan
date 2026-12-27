import RokanKit
import SwiftUI

public struct EmptyPage: View {
    @Environment(SettingsStore.self) private var settings
    private let labelID: String
    private let identifier: String

    public init(_ labelID: String, identifier: String) {
        self.labelID = labelID
        self.identifier = identifier
    }

    public var body: some View {
        let theme = settings.theme
        Text(L(labelID))
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.textTertiary))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .accessibilityIdentifier(identifier)
    }
}

struct NoMatches: View {
    let title: String
    let page: String
    var detail: String?
    let clear: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(1)) {
            Text(title).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis))
            Text(detail ?? L("ui-filter-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            ActionButton("ui-clear-filter", icon: .x, identifier: "\(page)-clear-filter", busy: false, error: nil, action: clear)
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("\(page)-no-match")
    }
}

struct EmptyResults: View {
    let page: String
    let filtered: Bool
    var detail: String?
    let clear: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        Group {
            if filtered { NoMatches(title: L("ui-search-empty"), page: page, detail: detail, clear: clear) }
            else { EmptyPage("ui-search-empty", identifier: "\(page)-empty") }
        }
        .padding(settings.theme.spacing(3))
    }
}
