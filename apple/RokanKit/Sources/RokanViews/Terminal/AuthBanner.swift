// SSH authentication banners of a pane's connection; the one of a jump host on the way stands under its name. Treat
// server text as untrusted even after Rust strips controls. Render verbatim without Markdown or link detection.
// Dismissal applies to every pane for that connection.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct AuthBanner: View {
    let session: SessionView
    @Environment(PromptsStore.self) private var prompts
    @Environment(SettingsStore.self) private var settings

    static func banners(for session: SessionView, in snapshot: PromptsSnapshot) -> [BannerView] {
        if case .failed = session.status { return [] }
        guard case .ssh(let connection, _) = session.target else { return [] }
        return snapshot.banners.filter { $0.connection == connection }
    }

    static func identifier(_ banner: BannerView, in session: SessionView) -> String {
        "auth-banner-\(session.id)-\(banner.hop)"
    }

    var body: some View {
        let theme = settings.theme
        let font = theme.font(.body)
        ForEach(Self.banners(for: session, in: prompts.snapshot), id: \.hop) { banner in
            let identifier = Self.identifier(banner, in: session)
            HStack(alignment: .top, spacing: theme.spacing(2)) {
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    if let jump = banner.jump {
                        Text(verbatim: jump).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary)).lineLimit(1)
                    }
                    ViewThatFits(in: .vertical) {
                        text(banner.text, font: font, identifier: identifier)
                        ScrollView { text(banner.text, font: font, identifier: identifier).overlayScrollers() }
                    }
                    .frame(maxHeight: ceil(font.ascender - font.descender + font.leading) * 6, alignment: .top)
                }
                IconButton(labelID: "ui-banner-dismiss", identifier: "\(identifier)-dismiss") {
                    prompts.dismissBanner(banner)
                }
                .rokanTooltip(L("ui-banner-dismiss"))
            }
            .padding(theme.spacing(2))
            .background(theme.color(.panel))
        }
    }

    private func text(_ value: String, font: NSFont, identifier: String) -> some View {
        Text(verbatim: value)
            .font(Font(font))
            .foregroundStyle(settings.theme.color(.text))
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .accessibilityIdentifier(identifier)
    }
}
