import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct BootTests {
    @Test func startupTitlesAndActions() async throws {
        #expect(BootView.reason("k", message: "k") == "" && BootView.reason("r", message: "k") == "r")
        #expect(BootView.reason(nil, message: "k") == nil)
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let host = TestStatusHost()
        defer { host.close() }
        host.window.setContentSize(NSSize(width: 672, height: 600))
        let retry = ["boot-quit", "boot-retry"]
        let missing = ["boot-restore", "cloud-restore-open", "boot-reset", "boot-quit"]
        let code = "errSecInteractionNotAllowed (-25308)"
        let cases: [(BootState?, String, [String])] = [
            (.keyStoreDenied(message: "denied"), "Rokan needs keychain access", retry),
            (.keyStoreUnavailable(message: "unavailable", code: code), "Cannot read the keychain", retry),
            (.rootMissing(message: "missing", recoverable: false), "Master key not found in the keychain", missing),
            (.rootMissing(message: "missing", recoverable: true), "Master key not found in the keychain", missing + ["boot-words-file", "boot-recover"]),
            (.dataDirInUse, "Rokan is already running", retry),
            (.needsRestart, "Reopen Rokan", ["restore-quit"]),
            (.failed(message: "database error"), "Rokan cannot start", retry),
            (nil, "Starting", []),
        ]
        for (state, title, expected) in cases {
            let view = BootView(model: fixture.model, problem: state, quit: {}, confirm: { _ in false })
                .environment(fixture.model).environment(fixture.model.settings)
            host.present(NSHostingView(rootView: view))
            #expect(host.texts.contains(title), "\(title)")
            let buttons = AX.all(in: host.window.contentView).filter { AX.get($0, "accessibilityRole") as? String == "AXButton" }
            #expect(buttons.map { AX.identifier($0) ?? "" }.sorted() == expected.sorted(), "\(title)")
            #expect((host.element("boot-message") != nil) == (state != nil))
            if case .keyStoreUnavailable = state { #expect(host.texts.contains("System returned " + code)) }
            if case .failed = state {
                #expect(host.texts.contains("database error"))
                #expect(host.texts.contains { $0.contains("send the error message above to hello@rokan.dev.") })
            }
            host.dismiss()
        }
    }

    @Test func theKeychainWaitExplainsThePromptInTheLowerHalf() async throws {
        let fixture = try await Fixture.make(.firstRun)
        defer { fixture.model.shutdown() }
        let host = TestStatusHost()
        defer { host.close() }
        for height in [600.0, 120.0] {
            host.window.setContentSize(NSSize(width: 672, height: height))
            let view = BootView(model: fixture.model, problem: nil, waiting: true, quit: {}, confirm: { _ in false })
                .environment(fixture.model).environment(fixture.model.settings)
            host.present(NSHostingView(rootView: view))
            #expect(host.texts.contains("Rokan needs keychain access"))
            #expect(host.texts.contains(L("ui-boot-waiting-note")))
            #expect(host.texts.contains(L("ui-boot-denied-allow")))
            let title = try #require(host.element("boot-title"))
            if height == 600 {
                #expect(!AX.all(in: host.window.contentView).contains { AX.get($0, "accessibilityRole") as? String == "AXButton" })
                #expect(AX.frame(title).maxY < host.window.frame.minY + height / 2)
            } else {
                let scroll = try #require(host.window.contentView?.testDescendants.lazy.compactMap { $0 as? NSScrollView }.first)
                #expect(try #require(scroll.documentView).frame.height > scroll.contentSize.height)
            }
            host.dismiss()
        }
    }

    @Test func aWrongWordStaysOnTheRecoveryPage() async throws {
        let fixture = try await Fixture.make(.rootMissingRecoverable, settings: "{\"format\":1,\"welcome_done\":true}")
        defer { fixture.model.shutdown() }
        let (app, model) = (fixture.app, fixture.model)
        let form = RecoveryForm()
        var words = mockRecoveryWords().split(separator: " ").map(String.init)
        let right = words[2]
        words[2] = "zzzz"
        form.words.value = words.joined(separator: " ")
        form.newPassword.value = "one"
        form.repeated.value = "two"
        form.recover(model)
        #expect(form.problem == L("ui-lock-password-mismatch") && form.newPassword.value.isEmpty && form.repeated.value.isEmpty)
        #expect(model.pending == nil && app.mockCalls(call: MockCall.orphanMatches) == 0)

        form.recover(model)
        try await fixture.waitUntil { model.pending == nil && model.failure != nil }
        #expect(form.words.value == words.joined(separator: " "))

        words[2] = right
        form.words.value = words.joined(separator: " ")
        form.newPassword.value = "new-password"
        form.repeated.value = "new-password"
        let calls = app.mockCalls(call: MockCall.orphanMatches)
        form.recover(model)
        #expect(model.pending == .recover)
        form.recover(model)
        try await fixture.waitUntil { model.screen == .shell }
        #expect(app.mockCalls(call: MockCall.orphanMatches) == calls + 1)
        #expect(model.lock.password)
    }

    @Test(arguments: [true, false]) func bootSubmissionClaimsTheCurrentTurn(retry: Bool) async throws {
        let fixture = try await Fixture.make(retry ? .keyStoreDenied : .firstRun)
        defer { fixture.model.shutdown() }
        let action: BootAction = retry ? .retry : .finishWelcome
        let call = retry ? "lock_data_dir" : MockCall.saveSettings
        let before = fixture.app.mockCalls(call: call)
        for _ in 0..<2 {
            if retry { fixture.model.retry() } else { fixture.model.finishWelcome() }
            #expect(fixture.model.pending == action)
        }
        try await fixture.waitUntil { fixture.model.pending == nil && fixture.app.mockCalls(call: call) > before }
        #expect(fixture.app.mockCalls(call: call) == before + 1)
    }
}
