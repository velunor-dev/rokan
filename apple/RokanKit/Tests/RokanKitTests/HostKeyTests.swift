import AppKit
import Foundation
import RokanCore
import RokanKit
@testable import RokanViews
import SwiftUI
import Testing

@MainActor struct HostKeyTests {
    @MainActor struct Scene {
        let fixture: Fixture
        let stores: Stores
        let model: BannerModel

        static func make() async throws -> Scene {
            let (fixture, stores) = try await Fixture.stores(Fixture.showcase)
            try await fixture.waitUntil { stores.hosts.snapshot.total == Fixture.Showcase.total }
            return Scene(fixture: fixture, stores: stores, model: BannerModel())
        }

        func session(_ id: String) -> SessionView? {
            stores.sessions.snapshot.sessions.first { $0.id == id }
        }

        func issue(_ id: String, after old: UInt64? = nil) async throws -> HostKeyIssue {
            try await fixture.waitUntil { session(id)?.hostKey.map { $0.issue != old } ?? false }
            return try #require(session(id)?.hostKey)
        }

        func connected(_ id: String) async throws {
            try await fixture.waitUntil { session(id)?.status == .connected }
        }

        func failedOpen(_ n: Int, _ kind: HostKeyKind, _ source: MockKnownSource = .rokan) async throws -> (String, HostKeyIssue) {
            #expect(fixture.app.mockHostKeyIssue(kind: kind, source: source, session: nil))
            let id = stores.sessions.connect(connection: Fixture.Showcase.hosts[n])
            return (id, try await issue(id))
        }

        func connectedThenIssue(_ n: Int, _ kind: HostKeyKind) async throws -> (String, HostKeyIssue) {
            let id = stores.sessions.connect(connection: Fixture.Showcase.hosts[n])
            try await connected(id)
            #expect(fixture.app.mockHostKeyIssue(kind: kind, source: .rokan, session: id))
            return (id, try await issue(id))
        }
    }

    @Test func firstSeenOnlyInPrompt() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        s.fixture.app.mockPromptNext(prompt: .hostKey)
        let id = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
        try await s.fixture.waitUntil { !s.stores.prompts.snapshot.pending.isEmpty }
        #expect(s.session(id)?.hostKey == nil)
        PromptForm(prompt: s.stores.prompts.snapshot.pending[0]).submit(s.stores.prompts)
        try await s.connected(id)
        #expect(s.session(id)?.hostKey == nil)
    }

    @Test func replaceRequiresDetails() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, issue) = try await s.failedOpen(8, .mismatch)
        #expect(issue.kind == .mismatch && issue.action == .replace)
        #expect(issue.connection == Fixture.Showcase.hosts[8])
        #expect(!issue.state.isEmpty)
        #expect(BannerModel.hasDetails(issue))
        #expect(!s.model.expanded(session: id, issue: issue))
        #expect(s.model.action(issue, session: id) == nil)

        s.model.toggleDetails(session: id, issue: issue)
        #expect(s.model.expanded(session: id, issue: issue))
        #expect(s.model.action(issue, session: id) == .replace)
        #expect(!issue.known.isEmpty)
        #expect(issue.known.allSatisfy { $0.source == "Rokan" && $0.fingerprint.hasPrefix("SHA256:") })
        #expect(!issue.known.contains { $0.fingerprint == issue.fingerprint })

        await s.model.perform(.replace, session: id, issue: issue.issue, store: s.stores.sessions)
        #expect(s.model.failure(for: id) == nil)
        try await s.connected(id)
        #expect(s.session(id)?.hostKey == nil)
        #expect((s.session(id)?.generation ?? 0) > 1)
    }

    @Test func opensshConflictNoAction() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, issue) = try await s.failedOpen(9, .mismatch, .openssh)
        #expect(issue.action == nil)
        #expect(BannerModel.hasDetails(issue))
        #expect(s.model.action(issue, session: id) == nil)
        s.model.toggleDetails(session: id, issue: issue)
        #expect(issue.known.first?.source.hasSuffix("known_hosts") == true)
        #expect(s.model.action(issue, session: id) == nil)
    }

    @Test(arguments: [(10, HostKeyKind.revoked), (11, HostKeyKind.undecidable)])
    func revokedHasNoAction(n: Int, kind: HostKeyKind) async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, issue) = try await s.failedOpen(n, kind)
        #expect(issue.kind == kind)
        #expect(!issue.state.isEmpty && issue.fingerprint.hasPrefix("SHA256:"))
        #expect(!BannerModel.hasDetails(issue))
        #expect(s.model.action(issue, session: id) == nil)
        s.model.toggleDetails(session: id, issue: issue)
        #expect(s.model.action(issue, session: id) == nil)
    }

    @Test func certAuthorityTrust() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, issue) = try await s.failedOpen(0, .certAuthority)
        #expect(issue.action == .trust)
        #expect(BannerModel.hasDetails(issue))
        #expect(s.model.action(issue, session: id) == nil)
        s.model.toggleDetails(session: id, issue: issue)
        #expect(s.model.action(issue, session: id) == .trust)
        await s.model.perform(.trust, session: id, issue: issue.issue, store: s.stores.sessions)
        #expect(s.model.failure(for: id) == nil)
        try await s.connected(id)
        #expect((s.session(id)?.generation ?? 0) > 1)
    }

    @Test func unknownReconnect() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, issue) = try await s.connectedThenIssue(1, .unknown)
        #expect(issue.kind == .unknown && issue.action == nil)
        #expect(!BannerModel.hasDetails(issue))
        #expect(s.model.action(issue, session: id) == .reconnect)

        s.fixture.app.mockPromptNext(prompt: .hostKey)
        await s.model.perform(.reconnect, session: id, issue: issue.issue, store: s.stores.sessions)
        #expect(s.model.failure(for: id) == nil)
        try await s.fixture.waitUntil { !s.stores.prompts.snapshot.pending.isEmpty }
        let prompt = PromptForm(prompt: s.stores.prompts.snapshot.pending[0])
        guard case .hostKey = prompt.prompt.kind else {
            Issue.record("not a host key prompt: \(prompt.prompt.kind)")
            return
        }
        prompt.submit(s.stores.prompts)
        try await s.connected(id)
    }

    @Test func staleIssueShowsError() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, old) = try await s.connectedThenIssue(8, .mismatch)
        #expect(s.fixture.app.mockHostKeyIssue(kind: .mismatch, source: .rokan, session: nil))
        s.stores.sessions.reconnect(session: id)
        let new = try await s.issue(id, after: old.issue)
        #expect(new.issue != old.issue)

        let other = s.stores.sessions.connect(connection: Fixture.Showcase.hosts[1])
        let running = Task { await s.model.perform(.replace, session: id, issue: old.issue, store: s.stores.sessions) }
        await Task.yield()
        #expect(s.model.busy(for: id) == .replace)
        #expect(s.model.busy(for: other) == nil)
        await running.value
        #expect(s.model.busy(for: id) == nil)
        #expect(s.model.failure(for: id) == L("host-key-issue-stale"))
        #expect(s.model.failure(for: other) == nil)
        #expect(s.session(id)?.hostKey?.issue == new.issue)

        #expect(!s.model.expanded(session: id, issue: new))
        let session = try #require(s.session(id))
        let heights = [s.model, BannerModel()].map { model in
            let view = NSHostingView(
                rootView: HostKeyPanel(session: session, issue: new, store: s.stores.sessions, model: model)
                    .frame(width: 600).environment(s.fixture.model.settings)
            )
            view.frame = NSRect(x: 0, y: 0, width: 600, height: 400)
            view.layoutSubtreeIfNeeded()
            return view.fittingSize.height
        }
        #expect(heights[0] > heights[1])
    }

    @MainActor final class Gates {
        var waiting: [String: CheckedContinuation<Void, Never>] = [:]

        func hold(_ session: String) async {
            await withCheckedContinuation { waiting[session] = $0 }
        }

        func open(_ session: String) {
            waiting.removeValue(forKey: session)?.resume()
        }
    }

    @Test func overlappingSessionsKeepTheirState() async throws {
        let model = BannerModel()
        for aFirst in [true, false] {
            let (a, b) = ("a", "b")
            let gates = Gates()
            let running = { (session: String) in
                Task {
                    await model.run(.replace, session: session) {
                        await gates.hold(session)
                        return "fail \(session)"
                    }
                }
            }
            let tasks = [a: running(a), b: running(b)]
            try await Fixture.waitUntil { gates.waiting.count >= 2 }
            #expect(model.busy(for: a) == .replace && model.busy(for: b) == .replace)
            let (early, late) = aFirst ? (a, b) : (b, a)
            gates.open(early)
            await tasks[early]?.value
            #expect(model.busy(for: early) == nil)
            #expect(model.busy(for: late) == .replace)
            #expect(model.failure(for: early) == "fail \(early)")
            #expect(model.failure(for: late) == nil)
            gates.open(late)
            await tasks[late]?.value
            #expect(model.busy(for: late) == nil)
            #expect(model.failure(for: a) == "fail a")
            #expect(model.failure(for: b) == "fail b")
        }
    }

    @Test func detailsResetOnNewIssue() async throws {
        let s = try await Scene.make()
        defer { s.fixture.model.shutdown() }
        let (id, old) = try await s.connectedThenIssue(8, .mismatch)
        s.model.toggleDetails(session: id, issue: old)
        #expect(s.model.expanded(session: id, issue: old))
        #expect(s.fixture.app.mockHostKeyIssue(kind: .mismatch, source: .rokan, session: nil))
        s.stores.sessions.reconnect(session: id)
        let new = try await s.issue(id, after: old.issue)
        #expect(!s.model.expanded(session: id, issue: new))
        #expect(s.model.action(new, session: id) == nil)
    }
}
