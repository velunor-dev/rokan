// What a document window shows and does. The core reads and writes the file, the text lives in the view.
//
// The text comes in pieces and can be edited once all of them are in. They are not part of the undo history. After a
// reload the old text stays until the new one begins, and the place in it is found again at the end.
// Every edit gets a number. The core compares them, so what is typed while a save runs stays unsaved.
// A save asked for while one runs is only noted, and takes the text when its turn comes, unless what it was asked for is
// saved by then. After a failure or a lock there is none.
//
// The text is coloured for the rows on screen and some around them, off the main thread, one run at a time. A run that
// was overtaken by an edit is dropped and repeated.
import AppKit
import Observation
import RokanCore
import RokanKit

@MainActor @Observable public final class DocumentModel: NSObject, NSTextViewDelegate {
    private static let around = 200
    private static let longLine = 4096

    let document: Document
    let source: DocumentSource
    let scroll: NSScrollView
    @ObservationIgnored let view: DocumentTextView
    @ObservationIgnored let isLocked: @MainActor () -> Bool
    @ObservationIgnored private(set) lazy var parts = DocumentParts(self)
    @ObservationIgnored private(set) lazy var find = DocumentFind(self)
    @ObservationIgnored private let undo = UndoManager()

    private(set) var state: DocumentState
    private(set) var loaded = false
    private(set) var place = ""
    var wraps = true { didSet { view.wraps = wraps } }
    var goingTo = false
    var target = ""
    var targetProblem: String?

    @ObservationIgnored private var held: (revision: UInt64, pieces: UInt32)?
    @ObservationIgnored private var loading: Task<Void, Never>?
    @ObservationIgnored private var kept: (selection: NSRange, top: (character: Int, offset: CGFloat))?
    @ObservationIgnored private var change: UInt64 = 0
    @ObservationIgnored private var saving: Task<Bool, Never>?
    @ObservationIgnored private var wanted: UInt64 = 0
    @ObservationIgnored private var attempt = 0
    @ObservationIgnored private var syntax: Syntax?
    @ObservationIgnored private var coloring = false
    @ObservationIgnored private var colored: (version: Int, lines: Range<Int>)?

    init(_ document: Document, from source: DocumentSource, isLocked: @escaping @MainActor () -> Bool) {
        self.document = document
        self.source = source
        self.isLocked = isLocked
        state = document.state()
        (scroll, view) = DocumentTextView.make()
        super.init()
        view.delegate = self
        NotificationCenter.default.addObserver(
            self, selector: #selector(scrolled), name: NSView.boundsDidChangeNotification, object: scroll.contentView
        )
        refresh()
    }

    // `find` and `parts` do not own the model, so their work keeps it until it ends.
    @discardableResult func run(_ work: @escaping @MainActor () async -> Void) -> Task<Void, Never> {
        Task {
            await work()
            withExtendedLifetime(self) {}
        }
    }

    func close() {
        loading?.cancel()
        find.close()
        parts.clear()
        view.isEditable = false
        document.close()
    }

    func lock() {
        parts.suspend()
        find.stop()
        forgetTarget()
        refresh()
    }

    func unlock() {
        refresh()
        if state.partial { parts.resume() }
    }

    func forgetTarget() {
        attempt += 1
        (goingTo, target, targetProblem) = (false, "", nil)
    }

    func refresh() {
        let next = document.state()
        if next != state { state = next }
        view.leastDigits = state.partial ? 9 : 3
        if state.status != .ready && state.status != .loading { clear() }
        if state.partial {
            if state.status == .ready, held?.revision != state.revision {
                clear()
                held = (state.revision, 0)
                go(to: 0)
            }
            return
        }
        parts.clear()
        settle()
        load()
    }

    private func clear() {
        guard held != nil else { return }
        held = nil
        (kept, loaded, syntax) = (nil, false, nil)
        forgetTarget()
        parts.clear()
        find.forget()
        undo.removeAllActions()
        view.isEditable = false
        view.textStorage?.setAttributedString(NSAttributedString())
    }

    private var behind: Bool {
        held?.revision == state.revision ? held!.pieces < state.pieces : state.pieces > 0
    }

    private func load() {
        guard loading == nil, behind, !isLocked() else { return }
        loading = Task { [weak self, document] in
            while !Task.isCancelled, let self, behind, !isLocked() {
                let before = state
                let piece = await Self.piece(of: document, after: held)
                if let piece { add(piece) }
                state = document.state()
                if piece == nil && state == before { break }
            }
            guard let self else { return }
            loading = nil
            if !state.partial { settle() }
        }
    }

    private nonisolated static func piece(of document: Document, after held: (revision: UInt64, pieces: UInt32)?) async -> DocumentText? {
        document.text(revision: held?.revision ?? 0, pieces: held?.pieces ?? 0)
    }

    private func add(_ piece: DocumentText) {
        guard let storage = view.textStorage else { return }
        let text = NSAttributedString(string: piece.text, attributes: view.attributes)
        if let held, held.revision == piece.revision {
            let selection = view.selectedRange()
            storage.append(text)
            view.setSelectedRange(selection)
            self.held = (held.revision, held.pieces + 1)
        } else {
            if held != nil && kept == nil { kept = (view.selectedRange(), view.top) }
            loaded = false
            view.isEditable = false
            undo.removeAllActions()
            find.forget()
            storage.setAttributedString(text)
            view.setSelectedRange(NSRange())
            syntax = document.syntax(utf16: true)
            held = (piece.revision, 1)
        }
        textChanged()
    }

    private func settle() {
        let done = state.status == .ready && !behind && held?.revision == state.revision
        if done && !loaded, let kept {
            self.kept = nil
            let start = min(kept.selection.location, view.length)
            view.setSelectedRange(NSRange(location: start, length: min(kept.selection.length, view.length - start)))
            view.scroll(to: kept.top.character, offset: kept.top.offset)
        }
        if done && !loaded { find.textChanged() }
        if loaded != done { loaded = done }
        if view.isEditable != (done && state.editable) { view.isEditable = done && state.editable }
        updatePlace()
    }

    func textChanged() {
        if let line = view.touched { syntax?.edited(line: UInt32(line)) }
        view.touched = nil
        view.fitGutter()
        view.widen()
        updatePlace()
        color()
    }

    func takeSyntax() {
        syntax = document.syntax(utf16: true)
        textChanged()
    }

    public func textDidChange(_ notification: Notification) {
        change += 1
        document.edited(change: change)
        find.textChanged()
        textChanged()
    }

    public func textViewDidChangeSelection(_ notification: Notification) {
        updatePlace()
    }

    public func undoManager(for view: NSTextView) -> UndoManager? { undo }

    public func textView(_ textView: NSTextView, doCommandBy selector: Selector) -> Bool {
        switch selector {
        case #selector(NSResponder.cancelOperation(_:)): find.close()
        case #selector(NSResponder.moveToBeginningOfDocument(_:)), #selector(NSResponder.scrollToBeginningOfDocument(_:)):
            guard state.partial else { return false }
            go(to: 0)
        case #selector(NSResponder.moveToEndOfDocument(_:)), #selector(NSResponder.scrollToEndOfDocument(_:)):
            guard state.partial else { return false }
            go(to: state.size)
        default: return false
        }
        return true
    }

    @objc func scrolled() {
        view.widen()
        if state.partial {
            parts.scrolled()
            updatePlace()
        }
        color()
    }

    private func updatePlace() {
        let next: String
        if state.partial {
            next = parts.offset.map(document.positionText) ?? ""
        } else {
            let caret = view.selectedRange().location
            let line = view.lineIndex(at: caret)
            next = held == nil ? "" : L("document-cursor", ["line": String(line + 1), "column": String(caret - view.line(at: caret).location + 1)])
        }
        if next != place { place = next }
    }

    @discardableResult func save(overwrite: Bool = false) async -> Bool {
        if let saving {
            wanted = change
            return await saving.value
        }
        guard loaded, state.editable else { return false }
        let task = Task {
            defer {
                saving = nil
                refresh()
            }
            var (overwrite, saved) = (overwrite, change)
            repeat {
                if view.hasMarkedText() {
                    view.inputContext?.discardMarkedText()
                    view.unmarkText()
                }
                view.breakUndoCoalescing()
                saved = change
                guard await document.save(change: saved, text: view.string, overwrite: overwrite) else { return false }
                overwrite = false
            } while wanted > saved && !isLocked()
            return true
        }
        saving = task
        return await task.value
    }

    func reload(encoding: String? = nil, asking confirmer: any Confirmer) async {
        if document.state().dirty {
            guard await confirmer.confirm(Confirmation(
                title: L("document-reload"), message: L("document-close-note"), action: L("document-reload"), cancel: L("ui-cancel"),
                identifier: "document-reload"
            )) else { return }
        }
        document.reload(encoding: encoding)
        refresh()
    }

    func dismissProblem() {
        document.dismiss()
        refresh()
    }

    func mayClose(asking confirmer: any Confirmer) async -> Bool {
        guard document.state().dirty else { return true }
        let answer = await confirmer.ask(Confirmation(
            title: L("document-close-title", ["name": state.name]), message: L("document-close-note"), action: L("ui-save"),
            other: L("document-discard"), cancel: L("ui-cancel"), identifier: "document-close", danger: false
        ))
        return switch answer {
        case .action: await save() && !document.state().dirty
        case .other: true
        case .cancel: false
        }
    }

    func go() async {
        targetProblem = nil
        attempt += 1
        let attempt = attempt
        let wanted = target.trimmingCharacters(in: .whitespaces)
        if state.partial {
            find.stop()
            do {
                let offset = try await document.locate(target: wanted)
                guard attempt == self.attempt, goingTo else { return }
                go(to: offset, around: wanted.hasSuffix("%") || wanted.hasSuffix("％"))
            } catch {
                if attempt == self.attempt && !isLocked() { targetProblem = error.message }
                return
            }
        } else {
            let count = view.starts.count + (view.open ? 1 : 0)
            let line: Int
            if wanted.hasSuffix("%") || wanted.hasSuffix("％"), let percent = Double(wanted.dropLast()), 0...100 ~= percent {
                line = Int(percent / 100 * Double(count - 1))
            } else if let number = Int(wanted), number > 0 {
                line = min(number, count) - 1
            } else {
                targetProblem = L("document-goto-invalid")
                return
            }
            view.reveal(NSRange(location: line < view.starts.count ? view.starts[line] : view.length, length: 0))
        }
        endGoingTo()
    }

    private func go(to offset: UInt64, around: Bool = false) {
        find.stop()
        run { [parts] in await parts.go(to: offset, around: around) }
    }

    func endGoingTo() {
        forgetTarget()
        focus()
    }

    func focus() {
        view.window?.makeFirstResponder(view)
    }

    func color() {
        guard !coloring, let syntax, let storage = view.textStorage else { return }
        let shown = view.shownLines
        let version = view.version
        guard !shown.isEmpty, colored.map({ $0.version != version || $0.lines.lowerBound > shown.lowerBound || $0.lines.upperBound < shown.upperBound }) ?? true
        else { return }
        let lines = max(0, shown.lowerBound - Self.around)..<min(view.starts.count, shown.upperBound + Self.around)
        let start = syntax.start(line: UInt32(lines.lowerBound))
        let text = text(of: Int(start.line)..<lines.upperBound, in: storage)
        coloring = true
        Task { [weak self] in
            let spans = await Self.spans(syntax, start: start, text: text, first: UInt32(lines.lowerBound))
            guard let self else { return }
            coloring = false
            if syntax === self.syntax && version == view.version {
                paint(spans, lines)
                colored = (version, lines)
            }
            color()
        }
    }

    private nonisolated static func spans(_ syntax: Syntax, start: SyntaxStart, text: String, first: UInt32) async -> [SyntaxSpan] {
        syntax.spans(start: start, text: text, first: first)
    }

    private func text(of lines: Range<Int>, in storage: NSTextStorage) -> String {
        let end = lines.upperBound < view.starts.count ? view.starts[lines.upperBound] : view.length
        let whole = NSRange(location: view.starts[lines.lowerBound], length: end - view.starts[lines.lowerBound])
        guard whole.length > 1 << 20 else { return storage.mutableString.substring(with: whole) }
        return lines.map { line in
            let start = view.starts[line]
            let end = line + 1 < view.starts.count ? view.starts[line + 1] : view.length
            guard end - start > Self.longLine else { return storage.mutableString.substring(with: NSRange(location: start, length: end - start)) }
            return storage.mutableString.substring(with: NSRange(location: start, length: Self.longLine)) + "\n"
        }.joined()
    }

    private func paint(_ spans: [SyntaxSpan], _ lines: Range<Int>) {
        guard let manager = view.layoutManager else { return }
        let end = lines.upperBound < view.starts.count ? view.starts[lines.upperBound] : view.length
        let start = view.starts[lines.lowerBound]
        manager.removeTemporaryAttribute(.foregroundColor, forCharacterRange: NSRange(location: start, length: end - start))
        for span in spans {
            let from = view.starts[Int(span.line)] + Int(span.start)
            let length = min(Int(span.end) - Int(span.start), end - from)
            guard length > 0 else { continue }
            manager.addTemporaryAttribute(
                .foregroundColor, value: TerminalPalette.ansi[Int(span.color)], forCharacterRange: NSRange(location: from, length: length)
            )
        }
    }
}
