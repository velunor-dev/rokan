// Find and replace in a document window. A loaded text is searched here, on a snapshot of it off the main thread, and all
// matches are marked. A larger file is searched on its host, so only when asked to, and only the next match is shown.
// Replacing all of them is one edit, so it is undone at once.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class DocumentFind {
    private nonisolated static let options: NSString.CompareOptions = [.caseInsensitive, .literal]
    private nonisolated static let window = 1 << 22

    private unowned let model: DocumentModel
    private(set) var isOpen = false
    private(set) var replaces = false
    private(set) var requests = 0
    private(set) var searching = false
    private(set) var current: Int?
    private(set) var total: Int?
    private(set) var problem: String?
    var replacement = ""
    var query = "" {
        didSet {
            guard query != oldValue else { return }
            forget()
            if !model.state.partial { search(from: model.view.selectedRange().location) }
        }
    }
    @ObservationIgnored private var task: Task<Void, Never>?
    @ObservationIgnored private var found: FoundText?

    init(_ model: DocumentModel) {
        self.model = model
    }

    private var view: DocumentTextView { model.view }

    var position: String? {
        if total == 0 { return L("ui-search-no-match") }
        return total.map { "\(current ?? 0)/\($0)" }
    }

    func open(replacing: Bool) {
        (isOpen, replaces) = (true, replacing && model.state.editable)
        requests += 1
        if total == nil && !model.state.partial { search(from: view.selectedRange().location) }
    }

    func close() {
        guard isOpen else { return }
        isOpen = false
        forget()
        model.focus()
    }

    func stop() {
        if searching { forget() }
    }

    func forget() {
        task?.cancel()
        (task, found, searching, current, total, problem) = (nil, nil, false, nil, nil, nil)
        view.matches = []
    }

    func textChanged() {
        guard isOpen else { return }
        forget()
        search(from: nil, after: .milliseconds(150))
    }

    private func search(from origin: Int?, after delay: Duration = .zero) {
        guard isOpen, !query.isEmpty else { return }
        let query = query
        task = model.run { [self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            let matches = await Self.matches(of: query, in: view.string)
            guard !Task.isCancelled else { return }
            view.matches = matches
            total = matches.count
            current = index(of: view.selectedRange()).map { $0 + 1 }
            if let origin, !matches.isEmpty { select(matches.partition { $0.location >= origin } % matches.count) }
        }
    }

    private nonisolated static func matches(of query: String, in text: String) async -> [NSRange] {
        let (text, overlap) = (text as NSString, 2 * query.utf16.count)
        var (matches, at): ([NSRange], Int) = ([], 0)
        while at < text.length, !Task.isCancelled {
            let area = NSRange(location: at, length: min(text.length - at, window + overlap))
            let match = text.range(of: query, options: options, range: area)
            if match.location != NSNotFound {
                matches.append(match)
                at = match.upperBound
            } else if area.upperBound < text.length {
                at = area.upperBound - overlap
            } else {
                break
            }
        }
        return matches
    }

    private func index(of range: NSRange) -> Int? {
        let index = view.matches.partition { $0.location >= range.location }
        return index < view.matches.count && view.matches[index] == range ? index : nil
    }

    private func select(_ index: Int) {
        current = index + 1
        view.reveal(view.matches[index])
    }

    func next(forward: Bool = true) async {
        guard !query.isEmpty else { return open(replacing: replaces) }
        if model.state.partial { return onHost(forward) }
        if !isOpen {
            (isOpen, replaces) = (true, false)
            search(from: nil)
        }
        await task?.value
        let (matches, from) = (view.matches, view.selectedRange())
        guard !matches.isEmpty else { return }
        if forward {
            let start = index(of: from) != nil ? from.upperBound : from.location
            select(matches.partition { $0.location >= start } % matches.count)
        } else {
            select((matches.partition { $0.upperBound > from.location } - 1 + matches.count) % matches.count)
        }
    }

    private func onHost(_ forward: Bool) {
        task?.cancel()
        model.forgetTarget()
        model.parts.overtake()
        let (document, query, size) = (model.document, query, model.state.size)
        let from = found.map { forward ? $0.end : $0.start } ?? model.parts.start ?? 0
        (searching, total, problem) = (true, nil, nil)
        task = model.run { [self] in
            do {
                var match = try await document.find(query: query, from: from, forward: forward)
                if match == nil, !Task.isCancelled {
                    match = try await document.find(query: query, from: forward ? 0 : size, forward: forward)
                }
                guard !Task.isCancelled else { return }
                searching = false
                found = match
                guard let match else { return total = 0 }
                let length = query.utf16.count
                if let character = model.parts.character(at: match.start), character + length <= view.length {
                    view.reveal(NSRange(location: character, length: length))
                } else {
                    await model.parts.go(to: match.start, selecting: length)
                }
            } catch {
                guard !Task.isCancelled else { return }
                searching = false
                if !model.isLocked() { problem = error.message }
            }
        }
    }

    func replace() async {
        await task?.value
        if view.isEditable, index(of: view.selectedRange()) != nil {
            view.insertText(replacement, replacementRange: view.selectedRange())
        }
        await next()
    }

    func replaceAll() async {
        await task?.value
        guard view.isEditable, let first = view.matches.first, let last = view.matches.last else { return }
        let span = NSRange(location: first.location, length: last.upperBound - first.location)
        let version = view.version
        let text = await Self.replaced(query, with: replacement, in: view.string, span)
        guard version == view.version, view.isEditable else { return }
        view.insertText(text, replacementRange: span)
    }

    private nonisolated static func replaced(_ query: String, with replacement: String, in text: String, _ span: NSRange) async -> String {
        let part = (text as NSString).substring(with: span) as NSString
        return part.replacingOccurrences(of: query, with: replacement, options: options, range: NSRange(location: 0, length: part.length))
    }
}

struct FindPanel: View {
    let model: DocumentModel
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        @Bindable var find = model.find
        let width = CGFloat(theme.metrics.detailWidth) * 0.625
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(spacing: theme.spacing(0)) {
                CommandField(
                    text: find.query, placeholder: L("document-find"), identifier: "document-find-text", request: find.requests,
                    focusOnAppear: true, icon: .magnifyingGlass, small: true, busy: find.searching, note: find.position
                ) {
                    find.query = $0
                } command: { selector in
                    let forward = NSApp.currentEvent?.modifierFlags.contains(.shift) != true
                    return command(selector) { await find.next(forward: forward) }
                }
                .frame(width: width)
                IconButton(
                    symbol: .caretUp, label: L("ui-search-previous"), action: { model.run { await find.next(forward: false) } },
                    identifier: "document-find-previous"
                )
                IconButton(
                    symbol: .caretDown, label: L("ui-search-next"), action: { model.run { await find.next() } }, identifier: "document-find-next"
                )
                IconButton(symbol: .x, label: L("ui-close-search"), action: { find.close() }, identifier: "document-find-close")
            }
            if let problem = find.problem {
                ErrorText(text: problem, role: .small).fixedSize(horizontal: false, vertical: true).frame(width: width, alignment: .leading)
                    .accessibilityIdentifier("document-find-problem")
            }
            if find.replaces {
                HStack(spacing: theme.spacing(0)) {
                    CommandField(
                        text: find.replacement, placeholder: L("document-replace-with"), identifier: "document-replace-text", small: true
                    ) {
                        find.replacement = $0
                    } command: { selector in
                        command(selector) { await find.replace() }
                    }
                    .frame(width: width)
                    Button(L("ui-shortcut-replace")) { model.run { await find.replace() } }
                        .accessibilityIdentifier("document-replace")
                    Button(L("document-replace-all")) { model.run { await find.replaceAll() } }
                        .accessibilityIdentifier("document-replace-all")
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            }
        }
        .padding(theme.spacing(1))
        .floating(radius: CGFloat(theme.metrics.radiusPanel))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(L("document-find"))
        .accessibilityIdentifier("document-find-panel")
    }

    private func command(_ selector: Selector, submit: @escaping @MainActor () async -> Void) -> Bool {
        switch selector {
        case #selector(NSResponder.insertNewline(_:)): model.run(submit)
        case #selector(NSResponder.cancelOperation(_:)): model.find.close()
        default: return false
        }
        return true
    }
}
