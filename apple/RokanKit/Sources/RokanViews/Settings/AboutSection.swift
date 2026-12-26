// Version, update controls and release notes. Access Sparkle only through the injected UpdateChecking service.
// Bundled notes use release-notes/<version>.<language>.md with English fallback. SwiftUI Text renders inline
// Markdown styles only, so reconstruct heading and list layout from the parsed blocks.
// The list of open source components runs to thousands of lines, which SwiftUI Text draws blank. The text view lays out
// only what is visible.
import Foundation
import RokanCore
import RokanKit
import SwiftUI

public enum UpdateState: Equatable, Sendable {
    case idle, checking, upToDate
    case available(version: String)
    case downloading(version: String)
    case ready(version: String)
    case failed(reason: String)
    case unsupported(reasonID: String)

    public var actionable: Bool {
        switch self {
        case .checking, .downloading, .unsupported: false
        default: true
        }
    }

    public var version: String? {
        switch self {
        case .available(let version), .downloading(let version), .ready(let version): version
        default: nil
        }
    }
}

@MainActor public protocol UpdateChecking: AnyObject, Sendable {
    var state: UpdateState { get }
    var automaticDownloads: Bool { get set }
    var newNotes: String? { get }
    var newer: String? { get }
    func check()
    func installAndRelaunch()
}

extension EnvironmentValues {
    @Entry public var updates: (any UpdateChecking)? = nil
}

@MainActor struct UpdateButton {
    let updates: any UpdateChecking

    var title: String? {
        switch updates.state {
        case .idle, .checking, .upToDate, .failed: L("ui-update-check")
        case .available(let version), .downloading(let version): L("ui-update-to", ["version": version])
        case .ready: L("ui-update-install")
        case .unsupported: nil
        }
    }

    var enabled: Bool { updates.state.actionable }

    var hint: String? {
        switch updates.state {
        case .idle, .available, .failed: nil
        case .checking: L("ui-update-checking")
        case .upToDate: L("ui-update-up-to-date")
        case .downloading(let version): L("ui-update-downloading", ["version": version])
        case .ready(let version): L("ui-update-ready", ["version": version])
        case .unsupported(let reasonID): L(reasonID)
        }
    }

    var error: String? {
        if case .failed(let reason) = updates.state { reason } else { nil }
    }

    func press() {
        switch updates.state {
        case .available, .ready: updates.installAndRelaunch()
        default: updates.check()
        }
    }
}

enum ReleaseNotes {
    static func file(in directory: URL, version: String, language: String) -> URL? {
        [language, "en"].lazy
            .map { directory.appending(path: "\(version).\($0).md") }
            .first { FileManager.default.fileExists(atPath: $0.path) }
    }

    static func render(_ markdown: String, heading: Font) -> AttributedString {
        guard let parsed = try? AttributedString(markdown: markdown) else { return AttributedString(markdown) }
        var out = AttributedString()
        var previousItem: Bool?
        for (intent, range) in parsed.runs[\.presentationIntent] {
            let kinds = intent?.components.map(\.kind) ?? []
            let ordinal = kinds.lazy.compactMap { if case .listItem(let ordinal) = $0 { ordinal } else { nil } }.first
            if let previousItem { out += AttributedString(previousItem && ordinal != nil ? "\n" : "\n\n") }
            if let ordinal { out += AttributedString(kinds.contains(.orderedList) ? "\(ordinal). " : "• ") }
            var piece = AttributedString(parsed[range])
            if kinds.contains(where: { if case .header = $0 { true } else { false } }) { piece.font = heading }
            out += piece
            previousItem = ordinal != nil
        }
        return out
    }
}

struct AboutSection: View {
    private struct Page: Identifiable {
        enum Content {
            case notes(AttributedString)
            case document(String)
            case components
        }

        let title: String
        let version: String?
        let content: Content
        var id: String { version ?? title }
    }

    private static let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? ""
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var app
    @Environment(\.updates) private var updates
    @State private var page: Page?

    var body: some View {
        let theme = settings.theme
        let version = Self.version
        let current = Bundle.main.resourceURL.flatMap {
            ReleaseNotes.file(in: $0.appending(path: "release-notes"), version: version, language: Labels.shared.language)
        }
        let license = Bundle.main.url(forResource: "LICENSE", withExtension: nil)
        let button = updates.map(UpdateButton.init)
        HStack(spacing: theme.spacing(3)) {
            WelcomeIcon(size: theme.spacing(6) * 2)
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text("Rokan").font(Font(theme.font(.dialogTitle))).foregroundStyle(theme.color(.textEmphasis))
                Text(L("ui-about-version", ["version": version])).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
            }
        }
        SettingsGroup(titleID: "ui-settings-updates") {
            SettingRow(titleID: "ui-about-software", hint: button == nil ? L("ui-update-off") : button?.hint, error: button?.error) {
                if let button, let title = button.title {
                    Button(title) { button.press() }
                        .disabled(!button.enabled)
                        .accessibilityIdentifier("about-update")
                }
            }
            if let updates, button?.title != nil {
                SettingRow(titleID: "ui-update-auto-download", hintID: "ui-update-auto-download-hint", error: nil) {
                    Toggle(L("ui-update-auto-download"), isOn: Binding(get: { updates.automaticDownloads }, set: { updates.automaticDownloads = $0 }))
                        .toggleStyle(RokanToggle())
                        .labelsHidden()
                        .accessibilityIdentifier("about-auto-download")
                }
            }
            SettingRow(titleID: "ui-release-notes", hintID: current == nil ? "ui-release-notes-missing" : nil, error: nil) {
                HStack(spacing: theme.spacing(2)) {
                    Button(L("ui-release-notes-current")) {
                        guard let current, let text = try? String(contentsOf: current, encoding: .utf8) else { return }
                        page = Page(title: L("ui-release-notes"), version: version, content: .notes(ReleaseNotes.render(text, heading: heading)))
                    }
                    .disabled(current == nil)
                    .accessibilityIdentifier("about-notes-current")
                    if let updates, let notes = updates.newNotes, let new = updates.state.version {
                        Button(L("ui-release-notes-new", ["version": new])) {
                            page = Page(title: L("ui-release-notes"), version: new, content: .notes(ReleaseNotes.render(notes, heading: heading)))
                        }
                        .accessibilityIdentifier("about-notes-new")
                    }
                }
            }
        }
        SettingsGroup(titleID: "ui-about-credits") {
            SettingRow(titleID: "ui-about-license", hintID: "ui-about-license-hint", error: nil) {
                Text("GPL-3.0")
                Button(L("ui-about-view-license")) {
                    guard let license, let text = try? String(contentsOf: license, encoding: .utf8) else { return }
                    page = Page(title: L("ui-about-license"), version: nil, content: .document(text))
                }
                .disabled(license == nil)
                .accessibilityIdentifier("about-license")
            }
            SettingRow(titleID: "ui-about-components", error: nil) {
                Button(L("ui-about-view-all")) {
                    page = Page(title: L("ui-about-components"), version: version, content: .components)
                }
                .accessibilityIdentifier("about-view-all")
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.textSecondary))
        .onChange(of: app.lockGeneration) { page = nil }
        .sheet(item: $page) { page in
            VStack(spacing: 0) {
                SheetHeader(title: page.title, subtitle: page.version, closeIdentifier: "release-notes-close") {
                    self.page = nil
                } accessory: {
                    EmptyView()
                }
                switch page.content {
                case .document(let text):
                    DocumentView(title: page.title, text: text, theme: theme)
                case .components:
                    ComponentsView(title: page.title)
                case .notes(let text):
                    ScrollView {
                        Text(text)
                            .font(Font(theme.font(.body)))
                            .foregroundStyle(theme.color(.text))
                            .textSelection(.enabled)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(theme.spacing(4))
                            .overlayScrollers()
                    }
                }
            }
            .frame(width: CGFloat(theme.metrics.sheetWidth), height: CGFloat(theme.metrics.sheetWidth) * 0.75)
            .background(theme.color(.panel))
            .cancelsOnEscape { self.page = nil }
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("sheet-release-notes")
        }
    }

    private var heading: Font {
        Font(settings.theme.font(.body, weight: .semibold))
    }
}

private struct ComponentsView: View {
    let title: String
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var app
    @State private var result: Result<String?, StoreError>?
    @State private var attempt = 0

    var body: some View {
        let theme = settings.theme
        Group {
            switch result {
            case nil:
                Spinner()
            case .success(let text?):
                DocumentView(title: title, text: text, theme: theme)
            case .success(nil):
                EmptyPage("ui-about-components-missing", identifier: "components-missing")
            case .failure(let error):
                VStack(spacing: theme.spacing(2)) {
                    Text(error.message)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textSecondary))
                        .multilineTextAlignment(.center)
                    Button(L("ui-retry")) { attempt += 1 }.accessibilityIdentifier("components-retry")
                }
                .padding(theme.spacing(4))
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .task(id: attempt) {
            result = nil
            let result = await app.components()
            if !Task.isCancelled { self.result = result }
        }
    }
}

private struct DocumentView: NSViewRepresentable {
    let title: String
    let text: String
    let theme: Theme

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = OverlayScrollView()
        scroll.hasVerticalScroller = true
        scroll.drawsBackground = false
        let view = NSTextView(usingTextLayoutManager: true)
        view.isRichText = false
        view.isEditable = false
        view.isSelectable = true
        view.isVerticallyResizable = true
        view.autoresizingMask = [.width]
        view.textContainer?.widthTracksTextView = true
        view.textContainer?.lineFragmentPadding = 0
        view.setAccessibilityLabel(title)
        view.string = text
        scroll.documentView = view
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSTextView else { return }
        view.font = theme.font(.body)
        view.textColor = theme.nsColor(.text)
        view.backgroundColor = theme.nsColor(.panel)
        view.textContainerInset = NSSize(width: theme.spacing(4), height: theme.spacing(4))
        scroll.styleOverlayScrollers(theme)
    }
}
