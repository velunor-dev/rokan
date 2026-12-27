import RokanCore
@testable import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Suite(.serialized) struct ComponentsTests {
    @Test func panelToggleLabelsNameTheEdgeAndState() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(.firstRun, locale: "zh-Hans")
            defer { fixture.model.shutdown() }
            for (edge, name) in [(PanelEdge.left, "侧栏"), (.bottom, "底部面板"), (.right, "详情")] {
                for (state, text) in [(true as Bool?, "已展开"), (false, "已收起"), (nil, "本页不可用")] {
                    let label = edge.accessibilityLabel(isOpen: state)
                    #expect(label.contains(name) && label.contains(text))
                }
            }
        }
    }

    #if DEBUG
    @Test func galleryFitsTheShotCanvas() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(.showcase, locale: "zh-Hans")
            defer { fixture.model.shutdown() }
            let gallery = ComponentsGallery().environment(fixture.model.settings)
            let ideal = NSHostingView(rootView: gallery.fixedSize()).fittingSize
            let fitted = NSHostingView(rootView: gallery.frame(width: 1440).fixedSize(horizontal: false, vertical: true)).fittingSize
            #expect(ideal.width <= 1440 && fitted.height <= 900)
        }
    }
    #endif

    @Test func returnCancelsDangerousActions() {
        let danger = ConfirmDialog(title: "Delete", description: "Permanent", action: "Delete", danger: true, cancel: {}, confirm: {})
        #expect(danger.cancelShortcut == .defaultAction && danger.confirmShortcut == nil)
        let normal = ConfirmDialog(title: "Save", description: "Save changes", action: "Save", danger: false, cancel: {}, confirm: {})
        #expect(normal.cancelShortcut == .cancelAction && normal.confirmShortcut == .defaultAction)
    }

    @Test func linesOfADetailGroupStandInFromTheEdgesLikeItsTitle() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let (theme, width) = (fixture.model.settings.theme, CGFloat(320))
        let group = DetailGroup(title: "HHH") { KeyValueLine(title: "HHH", value: "HHH", identifier: "line") }
        let view = NSHostingView(rootView: group.frame(width: width).environment(fixture.model.settings))
        view.frame.size = view.fittingSize
        view.layoutSubtreeIfNeeded()
        let bitmap = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: bitmap)
        let scale = CGFloat(bitmap.pixelsWide) / width
        let header = CGFloat(theme.metrics.h32)
        func ink(_ y: CGFloat) -> [CGFloat] {
            let rows = Int((y - 4) * scale)..<Int((y + 4) * scale)
            let ground = bitmap.colorAt(x: 0, y: rows.lowerBound)
            return (0..<bitmap.pixelsWide).filter { x in rows.contains { bitmap.colorAt(x: x, y: $0) != ground } }.map { CGFloat($0) / scale }
        }
        let inset = theme.spacing(2)
        let (title, line) = (ink(header / 2), ink(header + CGFloat(theme.metrics.h28) / 2))
        #expect(abs(try #require(title.first) - inset) < 4)
        #expect(abs(try #require(line.first) - inset) < 2)
        #expect(abs(try #require(line.last) - (width - inset)) < 2)
    }

    @Test func dialogsPanelsAndChartsUseTheThemeGrid() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        func size(_ view: some View) -> CGSize {
            NSHostingView(rootView: view.environment(fixture.model.settings)).fittingSize
        }
        let dialog = ConfirmDialog(title: "Delete", description: "Permanent", action: "Delete", danger: true, cancel: {}, confirm: {})
        #expect(size(dialog).width == 448)
        let form = FormDialog(title: "Form", close: {}, fields: { EmptyView() }, actions: { EmptyView() })
        #expect(size(form) == CGSize(width: 560, height: 56 + 32 + 64))
        let panel = PanelShell(title: "Events", trailing: { EmptyView() }) {
            ListRow(time: "11:00", state: .warn, text: "Warning")
        }
        let panelSize = size(panel.frame(width: 448))
        #expect(panelSize.height == 60)
        let samples = ChartSamples([0, 0.5, 1])
        #expect(size(SmoothAreaChart(samples: samples, label: "CPU", value: "100%")).height == 96)
        #expect(size(SmoothAreaChart(samples: samples, compact: true, label: "CPU", value: "100%")).height == 80)
    }

    @Test func curveSmoothsWithoutOvershootingAndKeepsNewestSample() {
        let rect = CGRect(x: 0, y: 0, width: 120, height: 100)
        var samples = ChartSamples()
        #expect(samples.curve(in: rect).isEmpty)
        samples.append(0)
        #expect(samples.curve(in: rect).currentPoint == CGPoint(x: 120, y: 100))
        samples.append(1)
        #expect(samples.curve(in: rect).currentPoint == CGPoint(x: 120, y: 0))
        samples.append(0)
        let path = samples.curve(in: rect)
        var points: [CGPoint] = []
        path.forEach { element in
            switch element {
            case let .move(to): points.append(to)
            case let .curve(to, first, second):
                let y = points.last!.y
                let range = min(y, to.y)...max(y, to.y)
                #expect(range.contains(first.y) && range.contains(second.y))
                points.append(to)
            default: Issue.record("Expected cubic segments")
            }
        }
        #expect(points == [CGPoint(x: 0, y: 100), CGPoint(x: 60, y: 50), CGPoint(x: 120, y: 100)])
        #expect(samples.values == [0, 1, 0])
    }

    private struct Hosted {
        let window: NSWindow
        let hosting: NSView

        @MainActor init(_ view: some View, _ fixture: Fixture, width: CGFloat, height: CGFloat) {
            let hosting = NSHostingView(rootView: view.dropdownHost().environment(fixture.model.settings).environment(WindowState()))
            self.hosting = hosting
            window = hosting.testWindow(width: width, height: height)
            window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
            window.orderFrontRegardless()
            hosting.layoutSubtreeIfNeeded()
        }

        @MainActor func close() {
            window.contentView = nil
            window.close()
        }

        @MainActor func view<Kind: NSView>(_ kind: Kind.Type, where matches: (Kind) -> Bool = { _ in true }) -> Kind? {
            var stack = [hosting]
            while let view = stack.popLast() {
                if let found = view as? Kind, matches(found) { return found }
                stack += view.subviews
            }
            return nil
        }
    }

    @Test func aStepShowsItsDetailAndItsTime() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let step = OrderStep(title: "Set up prod-db-01", mark: .running, detail: "Opened 28417/TCP.", deadline: 160)
        s.show(StepList(steps: [step], now: Date(timeIntervalSince1970: 100), countdown: tunnelCountdown))
        try await s.until { [step.title, "Opened 28417/TCP.", tunnelCountdown(seconds: 60)].allSatisfy(AX.texts(in: s.frame).joined().contains) }

        var waiting = step
        s.show(ForwardProgress(steps: [waiting], slow: nil))
        try await s.until { AX.texts(in: s.frame).joined().contains(tunnelCountdown(seconds: 0)) }
        waiting.deadline = UInt64(Date.now.timeIntervalSince1970) + 5
        s.show(ForwardProgress(steps: [waiting], slow: nil))
        for left: ClosedRange<UInt64> in [1...5, 0...0] {
            try await s.fixture.waitUntil(seconds: 10) { left.contains { AX.texts(in: s.frame).joined().contains(tunnelCountdown(seconds: $0)) } }
        }
        for left in [nil, 1.0] {
            let end = left.map { Date.now + $0 } ?? .distantPast
            let ticks = Box<[Date]>([])
            s.show(SecondClock(end: end) { now in Text(verbatim: "\(ticks.value.append(now))") }.id(end))
            try await s.fixture.waitUntil(seconds: 8) { left == nil ? !ticks.value.isEmpty : ticks.value.last == end }
            s.commitFrame()
            let drawn = ticks.value
            try await Task.sleep(for: .seconds(1.6))
            s.commitFrame()
            #expect(ticks.value == drawn)
        }
    }

    @Test func bannerPlacesButtonsBeforeDismiss() async throws {
        let fixture = try await Fixture.make(.firstRun)
        AX.enable(true)
        let done = Box<[String]>([])
        let hosted = Hosted(PanelBanner(title: "Failed", symbol: .warning, alert: true, buttons: [
            BannerButton(title: "Retry", enabled: false, help: "Not now", identifier: "retry") { done.value.append("retry") },
            BannerButton(title: "Remove", danger: true, identifier: "remove") { done.value.append("remove") },
        ], dismiss: { done.value.append("dismiss") }), fixture, width: 600, height: 60)
        defer {
            hosted.close()
            AX.enable(false)
            fixture.model.shutdown()
        }
        try await fixture.waitUntil(laying: hosted.hosting) { AX.find("remove", in: hosted.window) != nil }
        let retry = try #require(AX.find("retry", in: hosted.window))
        let remove = try #require(AX.find("remove", in: hosted.window))
        let close = try #require(AX.all(in: hosted.window).first { AX.name($0) == L("ui-close") })
        #expect(AX.frame(retry).maxX < AX.frame(remove).minX && AX.frame(remove).maxX < AX.frame(close).minX)
        #expect(!AX.enabled(retry) && AX.enabled(remove))
        #expect(AX.get(retry, "accessibilityHelp", legacy: "AXHelp") as? String == "Not now")
        AX.press(remove)
        AX.press(close)
        try await fixture.waitUntil { done.value == ["remove", "dismiss"] }
    }

    @Test func theToneOfABannerAndOfATailColoursTheText() async throws {
        let s = try await StoreScene.make()
        defer { s.close() }
        let theme = s.fixture.model.settings.theme
        let shows = { (color: ThemeColorName) in s.hosting.draws(theme.nsColor(color)) }
        s.show(PanelBanner(title: "Look", symbol: .warning, warning: true).frame(width: 300, height: 60))
        try await s.until { shows(.statusWarn) }
        s.show(KeyValueLine(title: "Due", value: "2027-01-01", identifier: "due", tail: ("8 days", .statusWarn)).frame(width: 300))
        try await s.until { shows(.statusWarn) && s.element("due") != nil }
        #expect(AX.texts(in: s.frame).joined().contains("2027-01-01 · 8 days"))
        s.show(KeyValueLine(title: "Due", value: "2027-01-01", identifier: "due").frame(width: 300))
        try await s.until { !shows(.statusWarn) }
    }

    private static func block(_ text: String, at first: UInt64, truncated: Bool = false) -> OutputBlock {
        let bytes = Data(text.utf8)
        return OutputBlock(version: 0, first: first, next: first + UInt64(bytes.count), bytes: bytes, truncated: truncated)
    }

    @MainActor final class Edits: NSObject, @MainActor NSTextStorageDelegate {
        var inserted: [Int] = []

        func textStorage(
            _ textStorage: NSTextStorage, didProcessEditing editedMask: NSTextStorageEditActions, range editedRange: NSRange, changeInLength delta: Int
        ) {
            if editedMask.contains(.editedCharacters) { inserted.append(editedRange.length) }
        }
    }

    @Test func liveOutputAppendsOnlyNewText() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let theme = fixture.model.settings.theme
        let live = LiveOutput.Coordinator()
        live.scroll.frame = NSRect(x: 0, y: 0, width: 600, height: 300)
        let storage = try #require(live.view.textStorage)
        let edits = Edits()
        storage.delegate = edits
        var output = ManageStore.JobOutput()
        for i in 0..<1000 {
            let line = "\(i) 插件 😀\n"
            output.append(Self.block(line, at: 0), stream: 1)
            live.show(output, label: "Output", theme: theme)
            #expect(edits.inserted.last == line.utf16.count)
        }
        #expect(edits.inserted.count == 1000 && live.view.string == output.text)
        live.show(output, label: "Output", theme: theme)
        #expect(edits.inserted.count == 1000)

        let kept = NSAttributedString.Key("kept")
        storage.addAttribute(kept, value: true, range: NSRange(location: 0, length: storage.length))
        let old = storage.length
        let dropped = "0 插件 😀\n1 插件 😀\n"
        output.append(Self.block("last\n", at: UInt64(dropped.utf8.count), truncated: true), stream: 1)
        live.show(output, label: "Output", theme: theme)
        let notice = L("ui-cert-truncated") + "\n"
        #expect(live.view.string == notice + output.text && output.text.hasPrefix("2 插件") && output.text.hasSuffix("999 插件 😀\nlast\n"))
        var range = NSRange()
        #expect(storage.attribute(kept, at: notice.utf16.count, longestEffectiveRange: &range, in: NSRange(location: 0, length: storage.length)) != nil)
        #expect(range == NSRange(location: notice.utf16.count, length: old - dropped.utf16.count))

        output.append(Self.block("again\n", at: 0), stream: 2)
        live.show(output, label: "Output", theme: theme)
        #expect(live.view.string == "again\n")
        live.show(ManageStore.JobOutput(), label: "Output", theme: theme)
        #expect(live.view.string.isEmpty)
    }

    @MainActor @Observable final class Source {
        var output = ManageStore.JobOutput()
        var width: CGFloat = 400
    }

    private struct Watched: View {
        let source: Source
        let theme: Theme
        var body: some View {
            LiveOutput(output: source.output, label: "Output", theme: theme).frame(width: source.width, height: 200)
        }
    }

    @Test func liveOutputStaysWhenScrolledUp() async throws {
        let fixture = try await Fixture.make(.firstRun)
        let source = Source()
        let line = { (i: Int) in "line \(i) of a longer output that wraps in a narrow panel\n" }
        func push(_ range: Range<Int>, first: UInt64 = 0) {
            let text = range.map(line).joined()
            source.output.append(Self.block(text, at: first, truncated: first > 0), stream: 1)
        }
        push(0..<200)
        let hosted = Hosted(Watched(source: source, theme: fixture.model.settings.theme), fixture, width: 600, height: 200)
        defer {
            hosted.close()
            fixture.model.shutdown()
        }
        let view = try #require(hosted.view(NSTextView.self))
        let clip = try #require(view.enclosingScrollView?.contentView)
        func shown(_ text: String) async throws {
            try await fixture.waitUntil(laying: hosted.hosting) { view.string.contains(text) }
        }
        var atEnd: Bool { abs(clip.bounds.maxY - view.frame.height) < 2 && view.frame.height > 1000 }
        func top() throws -> String {
            let layout = try #require(view.layoutManager), container = try #require(view.textContainer)
            let point = NSPoint(x: 0, y: clip.bounds.minY - view.textContainerOrigin.y + 1)
            let range = layout.characterRange(forGlyphRange: NSRange(location: layout.glyphIndex(for: point, in: container), length: 1), actualGlyphRange: nil)
            let text = view.string as NSString
            return text.substring(with: text.lineRange(for: range))
        }
        try await shown("line 199")
        try await fixture.waitUntil(laying: hosted.hosting) { atEnd }
        push(200..<210)
        try await shown("line 209")
        #expect(atEnd)
        source.width = 300
        try await fixture.waitUntil(laying: hosted.hosting) { view.frame.width == 300 && atEnd }

        clip.scroll(to: NSPoint(x: 0, y: 3000))
        let (origin, reading) = (clip.bounds.minY, try top())
        let selected = (view.string as NSString).range(of: "line 120 of")
        view.setSelectedRange(selected)
        push(210..<220)
        try await shown("line 219")
        #expect(clip.bounds.minY == origin)
        push(220..<230, first: UInt64((0..<20).map(line).joined().utf8.count))
        try await shown("line 229")
        #expect(!view.string.contains("line 19 ") && view.string.hasPrefix(L("ui-cert-truncated")))
        #expect(try top() == reading)
        #expect((view.string as NSString).substring(with: view.selectedRange()) == "line 120 of")

        clip.scroll(to: NSPoint(x: 0, y: view.frame.height - clip.bounds.height))
        push(230..<240)
        try await shown("line 239")
        #expect(atEnd)
    }

    @Test func splitCharacterIsHeldBack() {
        let text = "é 插件 😀\n"
        var output = ManageStore.JobOutput()
        for (i, byte) in text.utf8.enumerated() {
            let bytes = Data([byte])
            output.append(OutputBlock(version: 0, first: 0, next: UInt64(i + 1), bytes: bytes, truncated: false), stream: 1)
            #expect(text.hasPrefix(output.text) && !output.text.unicodeScalars.contains("\u{FFFD}"))
        }
        #expect(output.text == text)
        output.append(OutputBlock(version: 0, first: 3, next: 0, bytes: Data([0xE6, 0x8F]), truncated: true), stream: 1)
        #expect(output.text == "插件 😀\n" && output.first == 3)
        output.append(OutputBlock(version: 0, first: 3, next: 0, bytes: Data([0x92, 0xFF, 0x61]), truncated: true), stream: 1)
        #expect(output.text == "插件 😀\n插\u{FFFD}a")
        output.append(Self.block("new", at: 90), stream: 1)
        #expect(output.text == "new" && output.first == 90)
    }

    @Test(arguments: [
        ("", []), ("a", [0]), ("a\nb", [0, 2]), ("a\n", [0]), ("a\n\nb\n", [0, 2, 3]), ("a\r\n插件\r\n", [0, 3]),
        (String(repeating: "x\n", count: 20_000), Array(stride(from: 0, to: 40_000, by: 2))),
    ])
    func numberedTextKnowsItsLines(text: String, starts: [Int]) {
        let editor = NumberedTextView()
        editor.string = text
        #expect(editor.starts == starts)
        for (index, start) in starts.enumerated().suffix(3) {
            #expect(editor.number(at: start) == index + 1)
            #expect(editor.number(at: start + 1) == (starts.contains(start + 1) ? index + 2 : index + 1))
        }
        editor.setSelectedRange(NSRange(location: 0, length: 0))
        editor.insertText("first\n", replacementRange: editor.selectedRange())
        #expect(editor.starts == [0] + starts.map { $0 + 6 })
    }

    @Test func numberedTextFollowsEdits() {
        var random = SystemRandomNumberGenerator()
        let editor = NumberedTextView()
        for _ in 0..<500 {
            let length = editor.textStorage!.length
            let at = Int.random(in: 0...length, using: &random)
            let range = NSRange(location: at, length: min(Int.random(in: 0...6, using: &random), length - at))
            let text = ["", "\n", "a", "\r\n", "b\n\nc", "插件😀\n", "\n\n\n", "long enough"].randomElement(using: &random)!
            editor.insertText(text, replacementRange: range)
            let units = Array(editor.string.utf16)
            let starts = [0] + units.indices.filter { units[$0] == 0x0A }.map { $0 + 1 }
            #expect(editor.starts + (editor.open ? [units.count] : []) == starts && editor.open == (starts.last == units.count))
        }
    }

    private static func tabs(_ count: Int) -> [RokanViews.Choice<Int>] {
        (0..<count).map { Choice(value: $0, title: $0 == 0 ? "List" : "Plugin \($0)", identifier: "tab-\($0)", mark: $0 == 11 ? .alert : $0 == 1 ? .busy : nil) }
    }

    @Test func tabsKeepTheSelectedOneVisible() async throws {
        for count in 1...12 {
            let choices = Self.tabs(count)
            for selected in 0..<count {
                for room in min(count, 2)...count {
                    let shown = PanelTabs.visible(room, of: choices, selected: selected).map(\.value)
                    #expect(shown.count == room && shown[0] == 0 && shown.contains(selected) && shown == shown.sorted())
                    #expect(shown.dropLast() == Array(0..<(room - 1))[...])
                }
            }
        }
        let fixture = try await Fixture.make(.firstRun)
        AX.enable(true)
        defer {
            AX.enable(false)
            fixture.model.shutdown()
        }
        for width in [120, 260, 420, 900] as [CGFloat] {
            for count in [1, 2, 5, 12] {
                for selected in Set([0, count / 2, count - 1]) {
                    let hosted = Hosted(HStack(spacing: 0) {
                        PanelTabs(choices: Self.tabs(count), selected: selected, moreLabel: "Other") { _ in }
                        Spacer(minLength: 0)
                        Text(verbatim: "End").fixedSize().accessibilityIdentifier("end")
                    }, fixture, width: width, height: 60)
                    defer { hosted.close() }
                    try await fixture.waitUntil(laying: hosted.hosting) { AX.find("tab-0", in: hosted.window) != nil }
                    let shown = (0..<count).filter { AX.find("tab-\($0)", in: hosted.window) != nil }
                    let more = AX.all(in: hosted.window).first { AX.name($0) == "Other" }
                    let frames = (shown.compactMap { AX.frame("tab-\($0)", in: hosted.window) } + [more, AX.find("end", in: hosted.window)].compactMap { $0.map(AX.frame) })
                    #expect(shown.contains(selected), "width \(width), \(count) tabs, selected \(selected)")
                    #expect((more == nil) == (shown.count == count))
                    #expect(zip(frames, frames.dropFirst()).allSatisfy { $0.maxX <= $1.minX })
                    #expect(frames[0].minX >= hosted.window.frame.minX && frames.last!.maxX <= hosted.window.frame.maxX)
                    if width == 900 && count == 12 { #expect(shown.count > 8) }
                }
            }
        }
    }

    @Test func hiddenTabsAreInTheMenu() async throws {
        let fixture = try await Fixture.make(.firstRun)
        AX.enable(true)
        let picked = Box<[Int]>([])
        let hosted = Hosted(PanelTabs(choices: Self.tabs(12), selected: 10, moreLabel: "Other") { picked.value.append($0) }
            .frame(maxHeight: .infinity, alignment: .top), fixture, width: 300, height: 500)
        defer {
            hosted.close()
            AX.enable(false)
            fixture.model.shutdown()
        }
        let find = { (name: String) in AX.all(in: hosted.window).first { AX.name($0) == name } }
        try await fixture.waitUntil(laying: hosted.hosting) { find("Other") != nil }
        #expect(AX.value(try #require(find("Other"))) == "Plugin 11")
        AX.press(try #require(find("Other")))
        try await fixture.waitUntil(laying: hosted.hosting) { find("Plugin 11") != nil }
        #expect(AX.elements("tab-10", in: hosted.window).count == 1)
        AX.press(try #require(find("Plugin 11")))
        try await fixture.waitUntil { picked.value == [11] }
    }

    @Test func revealKeepsTextAndIsNotSpoken() async throws {
        let fixture = try await Fixture.make(.firstRun)
        AX.enable(true)
        let buffer = SecretBuffer()
        let commits = Box(0)
        let hosted = Hosted(TextInput(label: "Password", text: Bindable(buffer).value, identifier: "secret", reveals: true, focusOnAppear: true) { commits.value += 1 }
            .frame(width: 300), fixture, width: 400, height: 100)
        defer {
            hosted.close()
            AX.enable(false)
            fixture.model.shutdown()
        }
        try await fixture.waitUntil(laying: hosted.hosting) { hosted.window.firstResponder is NSTextView }
        #expect(hosted.view(NSSecureTextField.self) != nil)
        let editor = try #require(hosted.window.firstResponder as? NSTextView)
        editor.insertText("hunter-22", replacementRange: NSRange(location: 0, length: 0))
        try await fixture.waitUntil { buffer.value == "hunter-22" }
        func press(_ title: String) throws {
            let button = try #require(AX.find("secret-reveal", in: hosted.window))
            #expect(AX.name(button) == title)
            AX.press(button)
        }
        func spoken() -> [String] {
            let focused = AX.get(hosted.window, "accessibilityFocusedUIElement", legacy: "AXFocusedUIElement") as? NSObject
            return (AX.all(in: hosted.window) + [focused].compactMap { $0 }).flatMap { element -> [String] in
                let legacy = NSSelectorFromString("accessibilityAttributeValue:")
                let old = element.responds(to: legacy) ? ["AXValue", "AXSelectedText"].map { element.perform(legacy, with: $0)?.takeUnretainedValue() } : []
                let range = (element as? NSAccessibilityProtocol)?.accessibilityString(for: NSRange(location: 0, length: 9))
                return [AX.value(element), AX.name(element), range ?? ""] + (old + [AX.get(element, "accessibilitySelectedText")]).map { "\($0 ?? "")" }
            }
        }
        func caretAtEnd() -> Bool {
            guard let editor = hosted.window.firstResponder as? NSTextView else { return false }
            return editor.string.utf16.count == 9 && editor.selectedRange() == NSRange(location: 9, length: 0)
        }
        for _ in 0..<2 {
            try press(SecretLabels.show)
            try await fixture.waitUntil(laying: hosted.hosting) { hosted.view(NSSecureTextField.self) == nil && caretAtEnd() }
            #expect(hosted.view(NSTextField.self) { $0.isEditable }?.stringValue == "hunter-22")
            (hosted.window.firstResponder as? NSTextView)?.selectAll(nil)
            #expect(!spoken().contains { $0.contains("hunter") })
            try press(SecretLabels.hide)
            try await fixture.waitUntil(laying: hosted.hosting) { hosted.view(NSSecureTextField.self) != nil && caretAtEnd() }
        }
        #expect(buffer.value == "hunter-22" && commits.value == 0)
        #expect(hosted.window.makeFirstResponder(nil))
        try await fixture.waitUntil { commits.value == 1 }
    }
}
