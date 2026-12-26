// Tests About page update controls with a stub updater and localized release notes in temporary files.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor @Observable final class StubUpdates: UpdateChecking {
    var state: UpdateState
    var automaticDownloads = false
    var newNotes: String?
    var newer: String?
    private(set) var calls: [String] = []

    init(_ state: UpdateState) {
        self.state = state
    }

    func check() { calls.append("check") }

    func installAndRelaunch() { calls.append("install") }
}

@MainActor @Suite(.serialized) struct AboutSectionTests {
    @Test func theButtonFollowsEveryState() {
        let check = L("ui-update-check")
        let cases: [(UpdateState, title: String?, enabled: Bool, hint: String?, error: String?, call: String?)] = [
            (.idle, check, true, nil, nil, "check"),
            (.checking, check, false, L("ui-update-checking"), nil, nil),
            (.upToDate, check, true, L("ui-update-up-to-date"), nil, "check"),
            (.available(version: "0.2.0"), L("ui-update-to", ["version": "0.2.0"]), true, nil, nil, "install"),
            (.downloading(version: "0.2.0"), L("ui-update-to", ["version": "0.2.0"]), false,
             L("ui-update-downloading", ["version": "0.2.0"]), nil, nil),
            (.ready(version: "0.2.0"), L("ui-update-install"), true, L("ui-update-ready", ["version": "0.2.0"]), nil, "install"),
            (.failed(reason: "offline"), check, true, nil, "offline", "check"),
            (.unsupported(reasonID: "ui-update-move"), nil, false, L("ui-update-move"), nil, nil),
            (.unsupported(reasonID: "ui-update-off"), nil, false, L("ui-update-off"), nil, nil),
        ]
        for (state, title, enabled, hint, error, call) in cases {
            let stub = StubUpdates(state)
            let button = UpdateButton(updates: stub)
            #expect(button.title == title, "\(state)")
            #expect(button.enabled == enabled, "\(state)")
            #expect(button.hint == hint, "\(state)")
            #expect(button.error == error, "\(state)")
            if let call {
                button.press()
                #expect(stub.calls == [call], "\(state)")
            }
        }
    }

    @Test func unsupportedHintFollowsLanguage() async {
        await #expect(processExitsWith: .success) { @MainActor in
            let fixture = try await Fixture.make(.firstRun, locale: "zh_CN")
            defer { fixture.model.shutdown() }
            for id in ["ui-update-off", "ui-update-move"] {
                let button = UpdateButton(updates: StubUpdates(.unsupported(reasonID: id)))
                let initial = button.hint
                for tag in ["ja", "ko", "ru"] {
                    try await fixture.speaking(tag) {
                        #expect(button.hint == L(id))
                        #expect(button.hint != initial)
                    }
                }
            }
        }
    }

    @Test(arguments: [true, false]) func updateControlsRequireSupport(supported: Bool) async throws {
        let s = try await Scene(supported ? .idle : .unsupported(reasonID: "ui-update-move"))
        defer { s.close() }
        guard supported else {
            #expect(s.host.element("about-update") == nil && s.host.element("about-auto-download") == nil)
            #expect(s.host.texts.contains { $0.contains(L("ui-update-move")) })
            return
        }
        let toggle = try #require(s.host.element("about-auto-download"))
        #expect(s.host.texts.contains(L("ui-about-credits")))
        #expect(AX.enabled(toggle))
        AX.press(toggle)
        #expect(s.stub.automaticDownloads)
        try s.host.press("about-update")
        #expect(s.stub.calls == ["check"])
    }

    @Test func theComponentListOpensInADialog() async throws {
        let s = try await Scene(.idle)
        defer { s.close() }
        let app = s.fixture.app
        let calls = { app.mockCalls(call: MockCall.components) }
        #expect(!s.host.texts.contains("Sparkle") && !s.host.texts.contains("Simple Icons"))
        #expect(calls() == 0)

        app.mockComponentsMissing(missing: true)
        try s.openComponents()
        try await s.fixture.waitUntil { s.sheet("components-missing") != nil }
        try await s.closeSheet()

        app.mockComponentsMissing(missing: false)
        app.mockFailNext(call: MockCall.components)
        try s.openComponents()
        try await s.fixture.waitUntil { s.sheet("components-retry") != nil }
        AX.press(try #require(s.sheet("components-retry")))
        try await s.fixture.waitUntil { s.document != nil }
        let view = try #require(s.document)
        #expect(view.string.split(separator: "\n", omittingEmptySubsequences: false).count > 10_000)
        #expect(view.isSelectable && !view.isEditable)
        #expect(AX.name(view) == L("ui-about-components"))
        let clock = ContinuousClock()
        let took = clock.measure {
            for part in [0.0, 0.5, 1.0] {
                view.scroll(NSPoint(x: 0, y: view.frame.height * part))
                view.window?.displayIfNeeded()
                #expect(view.textLayoutManager?.textViewportLayoutController.viewportRange?.isEmpty == false)
            }
        }
        #expect(took < .seconds(1), "\(took)")
        try await s.closeSheet()

        #expect(calls() == 3)
        try s.openComponents()
        try await s.fixture.waitUntil { s.document != nil }
        #expect(calls() == 3)
    }

    @Test func closingTheDialogCancelsTheRequest() async throws {
        let s = try await Scene(.idle)
        defer { s.close() }
        #expect(s.fixture.app.mockHold(call: MockCall.components))
        try s.openComponents()
        try await s.fixture.waitUntil { s.fixture.app.mockCalls(call: MockCall.components) == 1 }
        try await s.closeSheet()
        #expect(s.fixture.app.mockRelease(call: MockCall.components))
        try s.openComponents()
        try await s.fixture.waitUntil { s.document != nil }
        #expect(s.fixture.app.mockCalls(call: MockCall.components) == 2)
    }

    @Test func newNotesNeedNotesAndAVersion() async throws {
        let s = try await Scene(.available(version: "0.2.0"))
        defer { s.close() }
        #expect(s.host.element("about-notes-new") == nil)
        s.stub.newNotes = "Faster."
        try await s.fixture.waitUntil { s.host.element("about-notes-new") != nil }
        #expect(AX.name(try #require(s.host.element("about-notes-new"))) == L("ui-release-notes-new", ["version": "0.2.0"]))
        s.stub.state = .upToDate
        try await s.fixture.waitUntil { s.host.element("about-notes-new") == nil }
    }

    @Test func notesFollowTheLanguageAndFallBackToEnglish() throws {
        let directory = FileManager.default.temporaryDirectory.appending(path: UUID().uuidString)
        try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: directory) }
        #expect(ReleaseNotes.file(in: directory, version: "0.1.0", language: "zh-Hans") == nil)
        let english = directory.appending(path: "0.1.0.en.md")
        try Data("English".utf8).write(to: english)
        #expect(ReleaseNotes.file(in: directory, version: "0.1.0", language: "zh-Hans") == english)
        let chinese = directory.appending(path: "0.1.0.zh-Hans.md")
        try Data("Chinese".utf8).write(to: chinese)
        #expect(ReleaseNotes.file(in: directory, version: "0.1.0", language: "zh-Hans") == chinese)
        #expect(ReleaseNotes.file(in: directory, version: "0.1.0", language: "en") == english)
        #expect(ReleaseNotes.file(in: directory, version: "0.2.0", language: "en") == nil)
    }

    @Test func markdownBlocksBecomeLines() {
        let markdown = "# What's new\n\nPlain **bold** text.\n\n- one\n- two\n\nAfter.\n\n1. first\n2. second"
        let rendered = ReleaseNotes.render(markdown, heading: .headline)
        #expect(String(rendered.characters) == "What's new\n\nPlain bold text.\n\n• one\n• two\n\nAfter.\n\n1. first\n2. second")
        #expect(rendered.runs.first?.font == .headline)
    }

    @MainActor private final class Scene {
        let fixture: Fixture
        let stub: StubUpdates
        let host = TestStatusHost()

        init(_ state: UpdateState) async throws {
            fixture = try await Fixture.make(Fixture.populated)
            stub = StubUpdates(state)
            host.window.setContentSize(NSSize(width: 900, height: 600))
            host.present(NSHostingView(rootView: AboutSection()
                .environment(\.updates, stub)
                .environment(WindowState())
                .environment(fixture.model.settings).environment(fixture.model)))
        }

        var document: NSTextView? {
            host.window.attachedSheet?.contentView?.testDescendants.lazy.compactMap { $0 as? NSTextView }.first
        }

        func sheet(_ identifier: String) -> NSObject? {
            host.window.attachedSheet.flatMap { AX.find(identifier, in: $0) }
        }

        func openComponents() throws {
            host.window.orderFrontRegardless()
            host.window.setFrameOrigin(NSPoint(x: -20000, y: -20000))
            try host.press("about-view-all")
        }

        func closeSheet() async throws {
            try await fixture.waitUntil { self.sheet("release-notes-close") != nil }
            AX.press(try #require(sheet("release-notes-close")))
            try await fixture.waitUntil { self.host.window.attachedSheet == nil }
        }

        func close() {
            host.close()
            fixture.model.shutdown()
        }
    }
}
