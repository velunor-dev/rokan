// Tests authentication forms and stale queue answers. RecordingPrompts must record only the shape of
// secret answers while forwarding their contents to the mock backend.
import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

final class RecordingPrompts: PromptsProtocol, @unchecked Sendable {
    private let real: any PromptsProtocol
    private let lock = NSLock()
    private var recorded: [String] = []

    init(_ real: any PromptsProtocol) {
        self.real = real
    }

    var calls: [String] { lock.withLock { recorded } }

    private func record(_ call: String) {
        lock.withLock { recorded.append(call) }
    }

    func answerHostKey(id: UInt64, accept: Bool) throws {
        record("hostKey:\(accept)")
        try real.answerHostKey(id: id, accept: accept)
    }

    func answerKeyboard(id: UInt64, answers: [String]?) throws {
        record("keyboard:\(answers.map { String($0.count) } ?? "nil")")
        try real.answerKeyboard(id: id, answers: answers)
    }

    func answerPassword(id: UInt64, password: String?) throws {
        record("password:\(password == nil ? "nil" : "set")")
        try real.answerPassword(id: id, password: password)
    }

    func cancelAll() {
        record("cancelAll")
        real.cancelAll()
    }

    func dismissBanner(connection: String, hop: String) {
        record("dismiss:\(connection):\(hop)")
        real.dismissBanner(connection: connection, hop: hop)
    }

    func state() -> PromptsSnapshot { real.state() }
}

@MainActor struct PromptTests {
    @MainActor struct Scene {
        let fixture: Fixture
        let stores: Stores
        let recording: RecordingPrompts
        let store: PromptsStore

        static func make() async throws -> Scene {
            let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
            let recording = RecordingPrompts(fixture.app.prompts())
            let scene = Scene(
                fixture: fixture, stores: stores, recording: recording,
                store: PromptsStore(prompts: recording, bridge: fixture.bridge)
            )
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return scene
        }

        func session(_ id: String) -> SessionView? {
            stores.sessions.snapshot.sessions.first { $0.id == id }
        }

        func connect(_ n: Int, prompt: MockPrompt?) async throws -> String {
            if let prompt { fixture.app.mockPromptNext(prompt: prompt) }
            let before = store.snapshot.pending.count
            let id = stores.sessions.connect(connection: Fixture.Showcase.hosts[n])
            if case .banner? = prompt { return id }
            if prompt != nil { try await fixture.waitUntil { store.snapshot.pending.count == before + 1 } }
            return id
        }

        func front() throws -> PromptForm {
            PromptForm(prompt: try #require(store.snapshot.pending.first))
        }

        func status(_ id: String, _ done: @MainActor (SessionStatus) -> Bool) async throws {
            try await fixture.waitUntil { session(id).map { done($0.status) } ?? false }
        }
    }

    @Test func deniedAccountPromptsForAuthorization() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let host = Fixture.Showcase.hosts[14]
        let stores = scene.stores
        stores.sessions.connect(connection: host)
        try await scene.fixture.waitUntil(seconds: 8) { stores.monitor.agent(connection: host)?.state == .denied }
        try await stores.monitor.installAgent(connection: host)
        try await scene.until { !stores.prompts.snapshot.pending.isEmpty }
        let prompt = try #require(stores.prompts.snapshot.pending.first)
        scene.hosting.rootView = AnyView(PromptBody(prompt: prompt, store: stores.prompts, more: nil, maxHeight: 600)
            .environment(scene.settings))
        try await scene.until { AX.find("prompt-submit", in: scene.frame) != nil }
        let submit = try #require(AX.find("prompt-submit", in: scene.frame))
        #expect(AX.name(submit) == "Authorize")
        let form = PromptForm(prompt: prompt)
        #expect(form.sudo == .authorize)
        #expect(form.instructions == L("prompt-sudo-authorize", ["user": "deploy", "host": prompt.name]))
    }

    @Test func sudoPasswordAndRetry() async throws {
        let scene = try await Scene.make()
        defer { scene.fixture.model.shutdown() }
        for action in [SudoAction.install, .uninstall] {
            let prompt = RokanCore.PromptView(id: 99, connection: "host", name: "db", kind: .sudo(user: "deploy", action: action, wrong: true))
            let form = PromptForm(prompt: prompt)
            #expect(form.title == L("prompt-sudo-title"))
            #expect(form.instructions.contains("db") && form.instructions.contains("deploy"))
            #expect(form.passwordLabel == "ui-prompt-sudo-password")
            #expect(form.retryError == L("prompt-sudo-wrong"))
            #expect(form.destructive == (action == .uninstall))
            form.password.value = "fixture"
            if action == .install { form.submit(scene.store) } else { form.cancel(scene.store) }
            #expect(form.password.value.isEmpty)
        }
        #expect(scene.recording.calls == ["password:set", "password:nil"])
    }

    @Test func wrongSudoPasswordShowsTheErrorUnderTheSecureField() async throws {
        let scene = try await ShellScene.make()
        AX.enable(true)
        defer { AX.enable(false); scene.close() }
        let prompt = RokanCore.PromptView(id: 3, connection: "host", name: "db", kind: .sudo(user: "deploy", action: .install, wrong: true))
        scene.hosting.rootView = AnyView(PromptBody(prompt: prompt, store: scene.stores.prompts, more: nil, maxHeight: 600)
            .environment(scene.settings))
        try await scene.until { AX.find("prompt-password-error", in: scene.frame) != nil }
        #expect(AX.texts(in: scene.frame).contains(L("prompt-sudo-wrong")))
        #expect(AX.find("prompt-password", in: scene.frame) != nil)
    }

    @Test func password() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(4, prompt: .password)
        let form = try s.front()
        let host = s.fixture.app.hosts().rows(offset: 0, limit: Fixture.Showcase.total).rows.first { $0.id == Fixture.Showcase.hosts[4] }
        #expect(form.title == L("ui-prompt-password-title"))
        #expect(form.prompt.connection == Fixture.Showcase.hosts[4])
        #expect(form.subtitle == host?.name)
        #expect(form.prompt.kind == .password(user: "root"))
        #expect(!form.cancelByDefault)
        #expect(form.fields.isEmpty)
        #expect(PromptView.more(s.store.snapshot) == nil)

        let hosting = NSHostingView(rootView: PromptView(store: s.store, maxHeight: 600).environment(s.fixture.model.settings))
        hosting.frame = NSRect(x: 0, y: 0, width: 480, height: 320)
        hosting.layoutSubtreeIfNeeded()

        form.password.value = "1"
        form.submit(s.store)
        #expect(s.store.error == nil)
        #expect(s.recording.calls == ["password:set"])
        try await s.status(id) { $0 == .connected }
        #expect(s.store.snapshot.pending.isEmpty)
    }

    @Test func cancelFails() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(4, prompt: .password)
        try s.front().cancel(s.store)
        #expect(s.recording.calls == ["password:nil"])
        try await s.status(id) {
            if case .failed = $0 { return true }
            return false
        }
        #expect(s.store.snapshot.pending.isEmpty)
    }

    @Test func keyboardFields() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(5, prompt: .keyboard)
        let form = try s.front()
        #expect(form.title == L("ui-prompt-auth-title"))
        #expect(form.fields == [
            PromptForm.Field(label: "Verification code", secure: false), PromptForm.Field(label: "Token", secure: true),
        ])
        #expect(form.answers.count == 2)

        let tall = NSHostingView(rootView: PromptView(store: s.store, maxHeight: 600).environment(s.fixture.model.settings))
        let short = NSHostingView(rootView: PromptView(store: s.store, maxHeight: 120).environment(s.fixture.model.settings))
        for view in [tall, short] {
            view.frame = NSRect(x: 0, y: 0, width: 480, height: 600)
            view.layoutSubtreeIfNeeded()
        }
        #expect(tall.fittingSize.height > 120)
        #expect(short.fittingSize.height <= 120)

        form.answers[0].value = "1"
        form.answers[1].value = "2"
        form.submit(s.store)
        #expect(s.store.error == nil)
        #expect(s.recording.calls == ["keyboard:2"])
        try await s.status(id) { $0 == .connected }
    }

    @Test func returnLeavesHostKeyPendingUntilEscape() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(0, prompt: .hostKey)
        let prompt = try s.front().prompt
        let window = NSWindow(contentRect: NSRect(x: -20000, y: -20000, width: 520, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        AX.enable(true)
        defer { AX.enable(false); s.fixture.close(window) }
        window.contentView = NSHostingView(rootView: PromptBody(prompt: prompt, store: s.store, more: nil, maxHeight: 500)
            .environment(s.fixture.model.settings))
        window.orderFrontRegardless()
        try await s.fixture.waitUntil(laying: window.contentView) { AX.find("prompt-trust", in: window) != nil }
        func key(_ text: String, _ code: UInt16) throws -> Bool {
            let event = try #require(NSEvent.keyEvent(
                with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: window.windowNumber, context: nil,
                characters: text, charactersIgnoringModifiers: text, isARepeat: false, keyCode: code
            ))
            return window.performKeyEquivalent(with: event)
        }
        #expect(try !key("\r", 36))
        #expect(s.store.snapshot.pending.first?.id == prompt.id)
        #expect(s.session(id)?.status == .connecting)
        #expect(try key("\u{1b}", 53))
        try await s.fixture.waitUntil { s.store.snapshot.pending.isEmpty }
        #expect(s.recording.calls == ["hostKey:false"])
    }

    @Test func hostKeyFirstSeen() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(0, prompt: .hostKey)
        let form = try s.front()
        guard case .hostKey(let host, let port, let algorithm, let fingerprint) = form.prompt.kind else {
            Issue.record("not a host key prompt: \(form.prompt.kind)")
            return
        }
        #expect(form.title == L("ui-prompt-hostkey-title"))
        #expect(form.cancelByDefault)
        #expect(form.subtitle == form.prompt.name)
        #expect(algorithm == "ssh-ed25519" && fingerprint.hasPrefix("SHA256:"))
        #expect(form.instructions == L("ui-prompt-hostkey-note", ["name": form.prompt.name]))
        #expect(FingerprintField.title("ui-hostkey-fingerprint", algorithm) == "\(L("ui-hostkey-fingerprint")) · ED25519")
        #expect(!host.isEmpty && port > 0)
        form.submit(s.store)
        #expect(s.recording.calls == ["hostKey:true"])
        try await s.status(id) { $0 == .connected }

        let refused = try await s.connect(1, prompt: .hostKey)
        try s.front().cancel(s.store)
        #expect(s.recording.calls == ["hostKey:true", "hostKey:false"])
        try await s.status(refused) {
            if case .failed = $0 { return true }
            return false
        }
    }

    @Test func queueFront() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let first = try await s.connect(4, prompt: .password)
        let second = try await s.connect(8, prompt: .password)
        let pending = s.store.snapshot.pending
        #expect(pending.count == 2)
        let shown = try s.front()
        #expect(shown.prompt.id == pending[0].id)
        #expect(PromptView.more(s.store.snapshot) == labelCount(id: "ui-prompt-more-n", n: 1))

        let notFront = PromptForm(prompt: pending[1])
        notFront.password.value = "1"
        notFront.submit(s.store)
        #expect(s.store.error != nil)
        #expect(s.store.snapshot.pending.map(\.id) == pending.map(\.id))

        shown.password.value = "1"
        shown.submit(s.store)
        #expect(s.store.error == nil)
        #expect(try s.front().prompt.id == pending[1].id)
        #expect(PromptView.more(s.store.snapshot) == nil)
        try await s.status(first) { $0 == .connected }

        shown.password.value = "1"
        shown.submit(s.store)
        #expect(s.store.error != nil)
        #expect(s.store.snapshot.pending.map(\.id) == [pending[1].id])

        let next = try s.front()
        next.password.value = "1"
        next.submit(s.store)
        try await s.status(second) { $0 == .connected }
    }

    @Test func secretClearedAfterAnswer() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        _ = try await s.connect(4, prompt: .password)
        let answered = try s.front()
        answered.password.value = "1"
        answered.submit(s.store)
        #expect(answered.password.value.isEmpty)

        _ = try await s.connect(5, prompt: .keyboard)
        let cancelled = try s.front()
        cancelled.answers.forEach { $0.value = "2" }
        cancelled.cancel(s.store)
        #expect(cancelled.answers.allSatisfy { $0.value.isEmpty })

        _ = try await s.connect(8, prompt: .password)
        let dropped = try s.front()
        dropped.password.value = "3"
        dropped.clear()
        #expect(dropped.password.value.isEmpty)
        dropped.cancel(s.store)
    }

    @Test(arguments: [(4, 4), (3, 0)]) func bannerDismiss(host: Int, hop: Int) async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let id = try await s.connect(host, prompt: .banner(text: "1"))
        try await s.status(id) { $0 == .connected }
        let session = try #require(s.session(id))
        let (connection, sender) = (Fixture.Showcase.hosts[host], Fixture.Showcase.hosts[hop])
        try await s.fixture.waitUntil { !AuthBanner.banners(for: session, in: s.store.snapshot).isEmpty }
        let banner = try #require(AuthBanner.banners(for: session, in: s.store.snapshot).first)
        #expect(banner.text == "1")
        #expect((banner.jump == nil) == (host == hop))
        let other = try #require(s.session(try await s.connect(hop, prompt: nil)))
        #expect(AuthBanner.banners(for: other, in: s.store.snapshot).isEmpty == (host != hop))
        var failed = session
        failed.status = .failed(message: "login failed")
        #expect(AuthBanner.banners(for: failed, in: s.store.snapshot).isEmpty)
        #expect(AuthBanner.identifier(banner, in: session) == "auth-banner-\(id)-\(sender)")

        let hosting = NSHostingView(
            rootView: AuthBanner(session: session).environment(s.fixture.model.settings).environment(s.store)
        )
        hosting.frame = NSRect(x: 0, y: 0, width: 480, height: 200)
        hosting.layoutSubtreeIfNeeded()

        s.store.dismissBanner(banner)
        #expect(s.recording.calls == ["dismiss:\(connection):\(sender)"])
        #expect(AuthBanner.banners(for: session, in: s.store.snapshot).isEmpty)
    }
}
