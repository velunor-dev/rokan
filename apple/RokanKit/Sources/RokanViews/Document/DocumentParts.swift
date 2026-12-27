// A file too large to load: a few parts of it stand in the text view next to each other. Near an end the next one is
// fetched and the far one dropped, while the rows on screen stay where they are. If they are in the far one by then, it
// stays instead.
//
// A jump to a known offset takes the text before it and the text from it on, so its place is the length of the former in
// any encoding. A percentage has no exact place. Whatever a later jump overtook is ignored.
// Line numbers are counted on the host, so they are asked for only once the text rests, and shown when they are known.
// After that they follow the parts that come and go.
// A lock ends what is under way with an error. It is not shown, and `resume` fetches what is missing.
import AppKit
import RokanCore

@MainActor @Observable final class DocumentParts {
    private static let limit = 16
    private static let rest = Duration.milliseconds(300)

    private struct Part {
        let start: UInt64
        let end: UInt64
        let length: Int
        let lines: Int
        let exact: Bool

        init(_ part: DocumentPart) {
            (start, end, length) = (part.start, part.end, part.text.utf16.count)
            lines = part.text.utf8.reduce(0) { $1 == 0x0A ? $0 + 1 : $0 }
            exact = part.end - part.start == UInt64(part.text.utf8.count)
        }
    }

    private struct Target {
        let offset: UInt64
        let around: Bool
        let selecting: Int
    }

    private unowned let model: DocumentModel
    private(set) var problem: String?
    @ObservationIgnored private var parts: [Part] = []
    @ObservationIgnored private var ends = (top: false, bottom: false) { didSet { view.atEnd = ends.bottom } }
    @ObservationIgnored private var jump = 0
    @ObservationIgnored private var target: Target?
    @ObservationIgnored private var filling = false
    @ObservationIgnored private var counting: Task<Void, Never>?
    @ObservationIgnored private var uncounted = false
    @ObservationIgnored private var passed = 0

    init(_ model: DocumentModel) {
        self.model = model
    }

    private var view: DocumentTextView { model.view }

    func clear() {
        jump += 1
        counting?.cancel()
        (parts, target, problem, filling, uncounted) = ([], nil, nil, false, false)
        (view.firstNumber, view.atEnd) = (1, true)
    }

    var offset: UInt64? {
        let top = view.top.character
        guard let (part, before) = part(at: top) else { return parts.last?.end }
        return part.start + UInt64(Double(part.end - part.start) * Double(top - before) / Double(part.length))
    }

    // Like `offset`, but exact where the bytes are UTF-8.
    var start: UInt64? {
        let top = view.top.character
        guard let (part, before) = part(at: top), part.exact, let text = view.textStorage?.mutableString else { return offset }
        return part.start + UInt64(text.substring(with: NSRange(location: before, length: top - before)).utf8.count)
    }

    private func part(at character: Int) -> (part: Part, before: Int)? {
        var before = 0
        for part in parts {
            if character < before + part.length { return (part, before) }
            before += part.length
        }
        return nil
    }

    func character(at offset: UInt64) -> Int? {
        var before = 0
        for part in parts {
            if part.start <= offset, offset < part.end {
                return part.end - part.start == UInt64(part.length) ? before + Int(offset - part.start) : nil
            }
            before += part.length
        }
        return nil
    }

    func go(to offset: UInt64, around: Bool = false, selecting length: Int = 0) async {
        guard model.state.partial else { return }
        jump += 1
        let jump = jump
        (problem, target) = (nil, Target(offset: offset, around: around, selecting: length))
        do {
            let found: [DocumentPart]
            if around {
                found = [try await model.document.part(at: .around(offset: offset))]
            } else {
                async let above = model.document.part(at: .before(offset: offset))
                async let below = model.document.part(at: .from(offset: offset))
                found = try await [above, below]
            }
            guard jump == self.jump else { return }
            show(found, at: offset, around: around, selecting: length)
        } catch {
            if jump == self.jump && !model.isLocked() { problem = error.message }
        }
    }

    private func show(_ found: [DocumentPart], at offset: UInt64, around: Bool, selecting length: Int) {
        counting?.cancel()
        (target, filling, uncounted) = (nil, false, false)
        parts = found.map(Part.init).filter { $0.length > 0 }
        ends = (found[0].start == 0 || offset == 0, !around && found[1].text.isEmpty)
        view.firstNumber = ends.top ? 1 : nil
        view.textStorage?.setAttributedString(NSAttributedString(string: found.map(\.text).joined(), attributes: view.attributes))
        model.takeSyntax()
        if around {
            let part = found[0]
            let share = Double(min(max(offset, part.start), part.end) - part.start) / Double(max(part.end - part.start, 1))
            let wanted = Int(share * Double(view.length))
            let line = view.line(at: wanted)
            let start = line.location < wanted && line.upperBound < view.length ? line.upperBound : line.location
            view.setSelectedRange(NSRange(location: start, length: 0))
            view.scroll(to: start, offset: 0)
        } else {
            let start = found[0].text.utf16.count
            view.setSelectedRange(NSRange(location: start, length: min(length, view.length - start)))
            view.scroll(to: start, offset: length > 0 ? (view.visibleRect.height / 3).rounded() : 0)
        }
        scrolled()
    }

    func scrolled() {
        fill()
        count()
    }

    // Ends a jump under way, except for the first one, without which there is nothing to show.
    func overtake() {
        guard target != nil, !parts.isEmpty else { return }
        jump += 1
        (target, filling) = (nil, false)
        scrolled()
    }

    func suspend() {
        jump += 1
        counting?.cancel()
        filling = false
    }

    func resume() {
        if let target {
            model.run { [self] in await go(to: target.offset, around: target.around, selecting: target.selecting) }
        } else {
            problem = nil
            scrolled()
        }
    }

    private func fill() {
        guard !filling, target == nil, problem == nil, !view.visibleRect.isEmpty, let first = parts.first, let last = parts.last else { return }
        let shown = view.visibleRect
        let up = !ends.top && shown.minY < 2 * shown.height
        guard up || !ends.bottom && view.frame.maxY - shown.maxY < 2 * shown.height else { return }
        filling = true
        let jump = jump
        model.run { [self] in
            do {
                let part = try await model.document.part(at: up ? .before(offset: first.start) : .from(offset: last.end))
                guard jump == self.jump else { return }
                if part.text.isEmpty {
                    if up { ends.top = true } else { ends.bottom = true }
                } else if parts.count < Self.limit || !showsEnd(top: !up) {
                    add(part, up)
                }
                filling = false
                scrolled()
            } catch {
                guard jump == self.jump else { return }
                filling = false
                if !model.isLocked() { problem = error.message }
            }
        }
    }

    private func showsEnd(top: Bool) -> Bool {
        let shown = view.shown
        return top ? shown.location < parts[0].length : shown.upperBound > view.length - parts.last!.length
    }

    private func add(_ added: DocumentPart, _ up: Bool) {
        guard let storage = view.textStorage else { return }
        let (part, top, selection) = (Part(added), view.top, view.selectedRange())
        let dropped = parts.count == Self.limit ? up ? parts.removeLast() : parts.removeFirst() : nil
        let gone = dropped?.length ?? 0
        let text = NSAttributedString(string: added.text, attributes: view.attributes)
        let shift: Int
        if up {
            storage.deleteCharacters(in: NSRange(location: storage.length - gone, length: gone))
            storage.insert(text, at: 0)
            parts.insert(part, at: 0)
            shift = part.length
            pass(-part.lines)
            if gone > 0 { ends.bottom = false }
            if part.start == 0 { ends.top = true }
        } else {
            storage.append(text)
            storage.deleteCharacters(in: NSRange(location: 0, length: gone))
            parts.append(part)
            shift = -gone
            pass(dropped?.lines ?? 0)
            if gone > 0 { ends.top = false }
        }
        let start = min(max(selection.location + shift, 0), storage.length)
        let end = min(max(selection.upperBound + shift, start), storage.length)
        view.setSelectedRange(NSRange(location: start, length: end - start))
        view.scroll(to: top.character + shift, offset: top.offset)
        model.takeSyntax()
    }

    private func pass(_ lines: Int) {
        passed += lines
        if let number = view.firstNumber { view.firstNumber = number + lines }
    }

    private func count() {
        guard view.firstNumber == nil, !uncounted, let start = parts.first?.start else { return }
        counting?.cancel()
        let jump = jump
        counting = model.run { [self] in
            try? await Task.sleep(for: Self.rest)
            guard !Task.isCancelled else { return }
            passed = 0
            let line = await model.document.lineAt(offset: start)
            guard !Task.isCancelled, jump == self.jump else { return }
            if let line { view.firstNumber = Int(line) + passed } else { uncounted = !model.isLocked() }
        }
    }
}
