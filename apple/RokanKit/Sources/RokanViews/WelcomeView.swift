// First-run setup. Show the effective language without overriding the system preference until an explicit pick.
// Pass the selected probe source to the shared import sheet. Restore can start before the main shell exists.
import Foundation
import RokanCore
import RokanKit
import SwiftUI

struct WelcomeView: View {
    let model: AppModel
    @Environment(SettingsStore.self) private var settings
    @Environment(ImportStore.self) private var importer
    @Environment(WindowState.self) private var window
    @Environment(\.displayScale) private var displayScale
    @State private var languageStatus = PickStatus()
    @State private var scaleStatus = PickStatus()

    static func importSources(_ sources: [SourceOption]) -> [SourceOption] {
        sources.filter { $0.kind == .sshConfig || $0.kind == .finalShell }
    }

    var body: some View {
        let theme = settings.theme
        let line = CGFloat(theme.metrics.separator) / displayScale
        VStack(alignment: .leading, spacing: theme.spacing(5)) {
            HStack(spacing: theme.spacing(3)) {
                WelcomeIcon()
                VStack(alignment: .leading, spacing: theme.spacing(1)) {
                    Text(L("ui-welcome-title"))
                        .font(Font(theme.font(.dialogTitle)))
                        .foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityAddTraits(.isHeader)
                        .accessibilityIdentifier("welcome-title")
                    Text(L("ui-welcome-subtitle"))
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                }
            }
            section("ui-language") {
                LanguagePicker(status: languageStatus, system: false)
            }
            section("ui-welcome-scale", note: "ui-welcome-scale-hint") {
                ScaleCards(status: scaleStatus)
            }
            section("ui-import-title", note: "ui-welcome-import-hint") {
                importRows(line: line)
            }
            VStack(spacing: theme.spacing(4)) {
                Rectangle().fill(theme.color(.separator)).frame(height: line)
                HStack(spacing: theme.spacing(2)) {
                    RestoreBackupButton(identifier: "welcome-restore")
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .disabled(model.pending == .finishWelcome)
                    CloudRestoreButton()
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .disabled(model.pending == .finishWelcome)
                    Spacer(minLength: 0)
                    ActionButton(
                        "ui-welcome-start", icon: nil, identifier: "welcome-continue",
                        busy: model.pending == .finishWelcome, error: model.failure?.message
                    ) {
                        model.finishWelcome()
                    }
                    .buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction)
                }
            }
        }
        .frame(width: CGFloat(theme.metrics.welcomeWidth))
        .padding(.bottom, theme.spacing(5))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .dropdownHost()
        .task { await importer.begin() }
        .windowSheets(window)
    }

    private func section(_ titleID: String, note: String? = nil, @ViewBuilder content: () -> some View) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(2)) {
                Text(L(titleID))
                    .font(Font(theme.font(.body)).weight(.semibold))
                    .foregroundStyle(theme.color(.textEmphasis))
                    .accessibilityAddTraits(.isHeader)
                if let note {
                    Text(L(note))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                }
            }
            content()
        }
    }

    @ViewBuilder private func importRows(line: CGFloat) -> some View {
        let theme = settings.theme
        let sources = Self.importSources(importer.snapshot.sources)
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
        if !sources.isEmpty {
            VStack(spacing: 0) {
                ForEach(Array(sources.enumerated()), id: \.element.kind) { index, source in
                    if index > 0 { Rectangle().fill(theme.color(.separator)).frame(height: line) }
                    importRow(source)
                }
            }
            .background(shape.fill(theme.color(.panel)))
            .overlay(shape.strokeBorder(theme.color(.separator), lineWidth: line))
        }
    }

    static func importTitle(_ source: SourceOption) -> String {
        source.kind == .sshConfig ? L("ui-welcome-import-ssh") : ImportModel.title(source.kind)
    }

    static func importLabel(_ source: SourceOption) -> String {
        L("ui-welcome-import-source", ["source": importTitle(source)])
    }

    private func importRow(_ source: SourceOption) -> some View {
        let theme = settings.theme
        let title = Self.importTitle(source)
        return HStack(spacing: theme.spacing(2) + theme.spacing(0)) {
            HStack(spacing: theme.spacing(1)) {
                Text(title)
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(source.available ? .textEmphasis : .textTertiary))
                if source.available, let path = source.path {
                    Text(verbatim: (path as NSString).abbreviatingWithTildeInPath)
                        .font(Font(theme.font(.mono)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !source.available || source.count != nil {
                Text(source.available ? labelCount(id: "ui-welcome-configs", n: source.count ?? 0) : L("ui-welcome-import-none"))
                    .font(Font(theme.font(.small)))
                    .foregroundStyle(theme.color(.textTertiary))
                    .fixedSize()
            }
            Button(L("ui-welcome-import-open")) { window.openImporter(source.kind) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .disabled(!source.available)
                .accessibilityLabel(Self.importLabel(source))
                .accessibilityIdentifier("welcome-\(ImportModel.identifier(source.kind))")
        }
        .padding(.leading, theme.spacing(3))
        .padding(.trailing, theme.spacing(1) + theme.spacing(0))
        .frame(height: CGFloat(theme.metrics.h40))
    }
}

struct WelcomeIcon: View {
    private static let icon = Bundle.main.url(forResource: "AppIcon", withExtension: "icns")
        .flatMap { NSImage(contentsOf: $0) } ?? NSImage(named: NSImage.applicationIconName)
    var size: CGFloat?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let side = size ?? CGFloat(settings.theme.metrics.h44)
        Image(nsImage: Self.icon ?? NSImage())
            .resizable()
            .frame(width: side, height: side)
            .accessibilityHidden(true)
    }
}
