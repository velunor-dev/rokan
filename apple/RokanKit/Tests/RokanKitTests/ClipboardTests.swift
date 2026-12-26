// Tests OSC 52 clipboard authorization through the mock SSH session and Bridge.
// Capture writes in memory to keep the system pasteboard untouched.
import Foundation
import RokanCore
import RokanKit
import RokanTerminal
import Testing

@MainActor @Suite(.serialized) struct ClipboardTests {
    @MainActor final class Box {
        var written: [String] = []
        var seen = 0
        var key = true
    }

    @MainActor struct Scene {
        let fixture: Fixture
        let sessions: Sessions
        let id: String
        let gate: ClipboardGate
        let box: Box

        var generation: UInt64 {
            sessions.state().sessions.first { $0.id == id }?.generation ?? 0
        }

        func feed() async throws {
            let seen = box.seen
            #expect(fixture.app.mockFeed(session: id, bytes: Data("\u{1b}]52;c;aGk=\u{7}".utf8)))
            try await fixture.waitUntil { box.seen == seen + 1 }
        }
    }

    private func scene() async throws -> Scene {
        let fixture = try await Fixture.make(Fixture.populated)
        let sessions = fixture.app.sessions()
        let id = sessions.connect(connection: try await fixture.firstConnectionID)
        try await fixture.waitUntil { sessions.state().sessions.first { $0.id == id }?.status == .connected }
        let box = Box()
        let gate = ClipboardGate(sessions: sessions, isAppActive: { true }, isWindowKey: { box.key }) { box.written.append($0) }
        fixture.bridge.onClipboard { session, generation, text in
            box.seen += 1
            gate.handle(session: session, generation: generation, text: text)
        }
        return Scene(fixture: fixture, sessions: sessions, id: id, gate: gate, box: box)
    }

    @Test(arguments: [true, false]) func clipboardRequiresKeyWindow(key: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        s.box.key = key
        try await s.feed()
        #expect(s.box.written == (key ? ["hi"] : []))
    }

    @Test func settingOff() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        try await s.fixture.model.settings.setOsc52Write(false)
        s.gate.handle(session: s.id, generation: s.generation, text: "hi")
        #expect(s.box.written.isEmpty)
    }

    @Test func lockedApp() async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.fixture.model.lock.locked }
        s.gate.handle(session: s.id, generation: s.generation, text: "hi")
        #expect(s.box.written.isEmpty)
        await s.fixture.model.unlock(password: "pw")
        try await s.fixture.waitUntil { !s.fixture.model.lock.locked }
        s.gate.handle(session: s.id, generation: s.generation, text: "hi")
        #expect(s.box.written == ["hi"])
    }

    @Test(arguments: [false, true]) func closedSessionRejectsOldGeneration(reconnect: Bool) async throws {
        let s = try await scene()
        defer { s.fixture.model.shutdown() }
        let old = s.generation
        if reconnect {
            #expect(s.fixture.app.mockExit(session: s.id))
            try await s.fixture.waitUntil {
                if case .exited = s.sessions.state().sessions.first(where: { $0.id == s.id })?.status { return true }
                return false
            }
            try s.sessions.reconnect(session: s.id)
            try await s.fixture.waitUntil { s.generation == old + 1 }
        } else {
            s.sessions.closeSession(session: s.id)
            try await s.fixture.waitUntil { !s.sessions.state().sessions.contains { $0.id == s.id } }
        }
        s.gate.handle(session: s.id, generation: old, text: "hi")
        #expect(s.box.written.isEmpty)
        guard reconnect else { return }
        s.gate.handle(session: s.id, generation: old + 1, text: "hi")
        #expect(s.box.written == ["hi"])
    }
}
