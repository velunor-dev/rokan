// Injectable system services. Production defaults reach real UI, files and pasteboard. Tests must supply
// isolated replacements. Present on the topmost sheet. Destructive confirmations have no Return equivalent.
// Distinguish a cancelled save from a failed write. PathSaver only selects the destination for a Rust write.
// The caller reads `on` of a ConfirmationOption after the answer.
//
// Open downloaded files only with the configured editor or the system plain-text editor, falling back to
// TextEdit. Never dispatch by the downloaded file's own type or pass it as command-line arguments.
//
// On lock, cancel nested sheets newest first. Compare the cancellation counter across suspension so even a
// panel that answered before the lock cannot return a usable choice after it.
//
// UnlockedConfirmer is the confirmation service of the open shell. A caller that has to fetch the question passes
// that work to ask(preparing:), so a lock during it drops the question even when the app is unlocked again by then.
// QuitGate and the reset on the boot page use the presenter itself: both also ask while there is no open shell.
import AppKit
import class RokanCore.Document
import struct RokanCore.ActionPrompt
import struct RokanCore.HostForwardLine
import enum RokanCore.PromptAnswer
import struct RokanCore.SecretGrant
import SwiftUI
import UniformTypeIdentifiers

@MainActor @Observable public final class ConfirmationOption {
    public let label: String
    public let note: String
    public var on = false

    public init(label: String, note: String) {
        (self.label, self.note) = (label, note)
    }
}

extension ConfirmationOption: Equatable {
    public nonisolated static func == (a: ConfirmationOption, b: ConfirmationOption) -> Bool { a === b }
}

public struct Confirmation: Equatable, Sendable {
    public let title: String
    public let message: String
    public let action: String
    public let other: String?
    public let cancel: String
    public let identifier: String
    public let warning: String?
    public let grants: [SecretGrant]
    public let stopsTitle: String?
    public let stops: [HostForwardLine]
    public let keepsTitle: String?
    public let keeps: [HostForwardLine]
    public let option: ConfirmationOption?
    public let danger: Bool

    init(_ prompt: ActionPrompt) {
        self.init(title: prompt.title, message: prompt.message, action: prompt.action, other: prompt.other,
                  cancel: prompt.cancel, identifier: prompt.identifier, warning: prompt.warning, grants: prompt.grants)
    }

    public init(title: String, message: String, action: String, other: String? = nil, cancel: String, identifier: String,
                warning: String? = nil, grants: [SecretGrant] = [], stopsTitle: String? = nil, stops: [HostForwardLine] = [],
                keepsTitle: String? = nil, keeps: [HostForwardLine] = [], option: ConfirmationOption? = nil, danger: Bool = true) {
        self.title = title
        self.message = message
        self.action = action
        self.other = other
        self.cancel = cancel
        self.identifier = identifier
        self.warning = warning
        self.grants = grants
        self.stopsTitle = stopsTitle
        self.stops = stops
        self.keepsTitle = keepsTitle
        self.keeps = keeps
        self.option = option
        self.danger = danger
    }
}

public typealias Answer = PromptAnswer

public protocol Confirmer: Sendable {
    @MainActor func ask(_ confirmation: Confirmation) async -> Answer
    @MainActor func ask(preparing prepare: @MainActor () async -> Confirmation?) async -> Answer
}

extension Confirmer {
    @MainActor public func ask(preparing prepare: @MainActor () async -> Confirmation?) async -> Answer {
        guard let confirmation = await prepare() else { return .cancel }
        return await ask(confirmation)
    }

    @MainActor public func confirm(_ confirmation: Confirmation) async -> Bool {
        await ask(confirmation) == .action
    }
}

public protocol FilePicker: Sendable {
    @MainActor func pick(directory: Bool, types: [UTType], showHidden: Bool) async -> String?
    @MainActor func pickMany() async -> [String]
}

public extension FilePicker {
    @MainActor func pick(directory: Bool, types: [UTType]) async -> String? {
        await pick(directory: directory, types: types, showHidden: false)
    }
}

public protocol FileSaver: Sendable {
    @MainActor func save(suggestedName: String, text: String) async throws -> Bool
}

public protocol PathSaver: Sendable {
    @MainActor func choose(suggestedName: String, ext: String) async -> String?
    @MainActor func chooseLog(suggestedName: String) async -> (path: String, redact: Bool)?
}

public protocol Revealer: Sendable {
    @MainActor func reveal(_ path: String)
}

public protocol EditorOpener: Sendable {
    @MainActor func open(_ path: String, with app: String) async -> Bool
}

public struct DocumentSource {
    public typealias Action = @MainActor () async -> String?

    public let openExternal: Action
    public let download: Action

    public init(openExternal: @escaping Action, download: @escaping Action) {
        (self.openExternal, self.download) = (openExternal, download)
    }
}

public protocol DocumentPresenter: Sendable {
    @MainActor func show(_ document: Document, from source: DocumentSource)
}

public protocol Pasteboard: Sendable {
    @MainActor func copy(_ text: String)
    @MainActor func copyLocal(_ text: String) -> @MainActor () -> Void
}

public protocol URLOpener: Sendable {
    @MainActor func open(_ url: URL) -> Bool
}

public protocol Clock: Sendable {
    func sleep(for duration: Duration) async throws
}

public struct UnlockedConfirmer: Confirmer {
    private let model: AppModel
    private let presenter: any Confirmer

    public init(model: AppModel, presenter: any Confirmer) {
        self.model = model
        self.presenter = presenter
    }

    @MainActor public func ask(_ confirmation: Confirmation) async -> Answer {
        await ask { confirmation }
    }

    @MainActor public func ask(preparing prepare: @MainActor () async -> Confirmation?) async -> Answer {
        guard let generation = model.unlockedGeneration, let confirmation = await prepare(),
              model.unlockedGeneration == generation else { return .cancel }
        return await presenter.ask(confirmation)
    }
}

public struct AlertConfirmer: Confirmer {
    private let window: @MainActor @Sendable () -> NSWindow?

    public init(window: @escaping @MainActor @Sendable () -> NSWindow?) {
        self.window = window
    }

    @MainActor public func ask(_ confirmation: Confirmation) async -> Answer {
        guard let window = window()?.topmostSheet else { return .cancel }
        let alert = NSAlert()
        alert.messageText = confirmation.title
        let lines = [confirmation.message, confirmation.warning].compactMap { $0 }
        alert.informativeText = (lines + confirmation.grants.map { $0.name + " · " + $0.tier.permission }).joined(separator: "\n")
        let action = alert.addButton(withTitle: confirmation.action)
        action.hasDestructiveAction = true
        action.keyEquivalent = ""
        action.setAccessibilityIdentifier("\(confirmation.identifier)-confirm")
        if let title = confirmation.other {
            let other = alert.addButton(withTitle: title)
            other.keyEquivalent = ""
            other.setAccessibilityIdentifier("\(confirmation.identifier)-other")
        }
        let cancel = alert.addButton(withTitle: confirmation.cancel)
        cancel.keyEquivalent = "\u{1b}"
        cancel.setAccessibilityIdentifier("\(confirmation.identifier)-cancel")
        let response = await ModalSheets.run(alert.window) { await alert.beginSheetModal(for: window) }
        return switch response {
        case .alertFirstButtonReturn: .action
        case .alertSecondButtonReturn where confirmation.other != nil: .other
        default: .cancel
        }
    }
}

public struct OpenPanelPicker: FilePicker {
    private let window: @MainActor @Sendable () -> NSWindow?

    public init(window: @escaping @MainActor @Sendable () -> NSWindow?) {
        self.window = window
    }

    @MainActor public func pick(directory: Bool, types: [UTType], showHidden: Bool) async -> String? {
        guard let window = window()?.topmostSheet else { return nil }
        let panel = NSOpenPanel()
        panel.showsHiddenFiles = showHidden
        panel.canChooseDirectories = directory
        panel.canChooseFiles = !directory
        panel.allowsMultipleSelection = false
        panel.allowedContentTypes = types
        return await ModalSheets.run(panel) { await panel.beginSheetModal(for: window) } == .OK ? panel.url?.path : nil
    }

    @MainActor public func pickMany() async -> [String] {
        guard let window = window()?.topmostSheet else { return [] }
        let panel = NSOpenPanel()
        panel.canChooseFiles = true
        panel.canChooseDirectories = true
        panel.allowsMultipleSelection = true
        return await ModalSheets.run(panel) { await panel.beginSheetModal(for: window) } == .OK ? panel.urls.map(\.path) : []
    }
}

public struct SavePanelSaver: FileSaver {
    private let window: @MainActor @Sendable () -> NSWindow?

    public init(window: @escaping @MainActor @Sendable () -> NSWindow?) {
        self.window = window
    }

    @MainActor public func save(suggestedName: String, text: String) async throws -> Bool {
        guard let window = window()?.topmostSheet else { return false }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = suggestedName
        panel.allowedContentTypes = [.plainText]
        guard await ModalSheets.run(panel, { await panel.beginSheetModal(for: window) }) == .OK, let url = panel.url else {
            return false
        }
        try Data(text.utf8).write(to: url, options: .atomic)
        return true
    }
}

public struct SavePanelPathSaver: PathSaver {
    private let window: @MainActor @Sendable () -> NSWindow?

    public init(window: @escaping @MainActor @Sendable () -> NSWindow?) {
        self.window = window
    }

    @MainActor public func chooseLog(suggestedName: String) async -> (path: String, redact: Bool)? {
        guard let window = window()?.topmostSheet else { return nil }
        let panel = NSSavePanel()
        panel.title = L("ui-log-export-title")
        panel.prompt = L("ui-log-export-confirm")
        panel.nameFieldStringValue = suggestedName
        panel.allowedContentTypes = UTType(filenameExtension: "log").map { [$0] } ?? []
        let hide = NSButton(checkboxWithTitle: L("ui-log-redact"), target: nil, action: nil)
        hide.state = .on
        let hint = NSTextField(wrappingLabelWithString: L("ui-log-redact-hint"))
        hint.font = .systemFont(ofSize: NSFont.smallSystemFontSize)
        hint.textColor = .secondaryLabelColor
        hint.preferredMaxLayoutWidth = 440
        let options = NSStackView(views: [hide, hint])
        options.orientation = .vertical
        options.alignment = .leading
        options.spacing = 4
        options.edgeInsets = NSEdgeInsets(top: 8, left: 0, bottom: 8, right: 0)
        options.setFrameSize(options.fittingSize)
        panel.accessoryView = options
        guard await ModalSheets.run(panel, { await panel.beginSheetModal(for: window) }) == .OK, let url = panel.url else { return nil }
        return (url.path, hide.state == .on)
    }

    @MainActor public func choose(suggestedName: String, ext: String) async -> String? {
        guard let window = window()?.topmostSheet else { return nil }
        let panel = NSSavePanel()
        panel.nameFieldStringValue = suggestedName
        panel.allowedContentTypes = UTType(filenameExtension: ext).map { [$0] } ?? []
        return await ModalSheets.run(panel) { await panel.beginSheetModal(for: window) } == .OK ? panel.url?.path : nil
    }
}

public struct SystemPasteboard: Pasteboard {
    public let name: NSPasteboard.Name
    private let report: @MainActor @Sendable (Bool) -> Void

    public init(name: NSPasteboard.Name = .general, report: @escaping @MainActor @Sendable (Bool) -> Void) {
        self.name = name
        self.report = report
    }

    @MainActor public func copy(_ text: String) {
        let board = NSPasteboard(name: name)
        board.clearContents()
        report(board.setString(text, forType: .string))
    }

    @MainActor public func copyLocal(_ text: String) -> @MainActor () -> Void {
        let board = NSPasteboard(name: name)
        let change = board.prepareForNewContents(with: .currentHostOnly)
        report(board.setString(text, forType: .string))
        return {
            if board.changeCount == change { board.clearContents() }
        }
    }
}

public struct WorkspaceOpener: URLOpener {
    public init() {}

    @MainActor public func open(_ url: URL) -> Bool {
        NSWorkspace.shared.open(url)
    }
}

public struct WorkspaceRevealer: Revealer {
    public init() {}

    @MainActor public func reveal(_ path: String) {
        NSWorkspace.shared.activateFileViewerSelecting([URL(filePath: path)])
    }
}

public struct WorkspaceEditorOpener: EditorOpener {
    public init() {}

    @MainActor public func open(_ path: String, with app: String) async -> Bool {
        let application = app.isEmpty
            ? NSWorkspace.shared.urlForApplication(toOpen: UTType.plainText) ?? URL(filePath: "/System/Applications/TextEdit.app")
            : URL(filePath: app)
        do {
            _ = try await NSWorkspace.shared.open(
                [URL(filePath: path)], withApplicationAt: application, configuration: NSWorkspace.OpenConfiguration()
            )
            return true
        } catch {
            return false
        }
    }
}

public struct SystemClock: Clock {
    public init() {}

    public func sleep(for duration: Duration) async throws {
        try await Task.sleep(for: duration)
    }
}

@MainActor public enum ModalSheets {
    private static var open: [NSWindow] = []
    private static var cancels = 0

    package static func run(_ sheet: NSWindow, _ begin: () async -> NSApplication.ModalResponse) async -> NSApplication.ModalResponse {
        let start = cancels
        open.append(sheet)
        defer { open.removeAll { $0 === sheet } }
        let response = await begin()
        return cancels == start ? response : .cancel
    }

    public static func cancelAll() {
        cancels += 1
        for sheet in open.reversed() {
            sheet.sheetParent?.endSheet(sheet, returnCode: .cancel)
        }
    }
}

extension NSWindow {
    package var topmostSheet: NSWindow {
        attachedSheet?.topmostSheet ?? self
    }
}

extension EnvironmentValues {
    @Entry public var confirmer: any Confirmer = AlertConfirmer { NSApp.mainWindow }
    @Entry public var filePicker: any FilePicker = OpenPanelPicker { NSApp.mainWindow }
    @Entry public var fileSaver: any FileSaver = SavePanelSaver { NSApp.mainWindow }
    @Entry public var pathSaver: any PathSaver = SavePanelPathSaver { NSApp.mainWindow }
    @Entry public var pasteboard: any Pasteboard = SystemPasteboard { _ in }
    @Entry public var clock: any Clock = SystemClock()
    @Entry public var urlOpener: any URLOpener = WorkspaceOpener()
    @Entry public var revealer: any Revealer = WorkspaceRevealer()
    @Entry public var editorOpener: any EditorOpener = WorkspaceEditorOpener()
    @Entry public var documentPresenter: (any DocumentPresenter)? = nil
    @Entry public var downloads: String = URL.downloadsDirectory.path
}
