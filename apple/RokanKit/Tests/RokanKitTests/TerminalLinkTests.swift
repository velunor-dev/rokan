// Tests OSC 8 link activation across frame changes and lock races.
// Replace confirmation and opening callbacks to avoid presenting alerts or launching a browser.
import AppKit
import RokanCore
@testable import RokanTerminal
import Testing

@MainActor @Suite(.serialized) struct TerminalLinkTests {
    @MainActor final class Calls {
        var opened: [String] = []
        var confirmed: [String] = []
        var answer = false
        var locked = false
        var pending: CheckedContinuation<Bool, Never>?
    }

    private func check(_ body: (TerminalViewTests.Scene, Calls) async throws -> Void) async throws {
        let s = try await TerminalViewTests.scene()
        let calls = Calls()
        let (open, confirm) = (TerminalLinks.open, TerminalLinks.confirm)
        TerminalLinks.open = { calls.opened.append($0.absoluteString) }
        TerminalLinks.confirm = { url, _ in
            calls.confirmed.append(url)
            return calls.answer
        }
        defer {
            (TerminalLinks.open, TerminalLinks.confirm) = (open, confirm)
            s.close()
        }
        try await body(s, calls)
    }

    private func link(_ uri: String) -> String {
        "\u{1b}]8;;\(uri)\u{7}link\u{1b}]8;;\u{7}"
    }

    @Test func opensWebLink() async throws {
        try await check { s, calls in
            s.feed(link("https://example.com"))
            s.tick()
            s.click(col: 1.5, row: 0.5)
            #expect(calls.opened.isEmpty)
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.opened == ["https://example.com"])
            #expect(calls.confirmed.isEmpty)
        }
    }

    @Test func confirmsOtherSchemes() async throws {
        try await check { s, calls in
            s.feed(link("ssh://host"))
            s.tick()
            s.click(col: 1.5, row: 0.5, .command)
            try await s.fixture.waitUntil { calls.confirmed == ["ssh://host"] }
            try await Task.sleep(for: .milliseconds(20))
            #expect(calls.opened.isEmpty)
            calls.answer = true
            s.click(col: 1.5, row: 0.5, .command)
            try await s.fixture.waitUntil { calls.opened == ["ssh://host"] }
        }
    }

    @Test func anAnswerAfterALockOpensNothing() async throws {
        try await check { s, calls in
            TerminalLinks.confirm = { url, _ in
                calls.confirmed.append(url)
                return await withCheckedContinuation { calls.pending = $0 }
            }
            s.view.inputLocked = { calls.locked }
            s.feed(link("ssh://host"))
            s.tick()
            s.click(col: 1.5, row: 0.5, .command)
            try await s.fixture.waitUntil { calls.pending != nil }
            calls.locked = true
            calls.pending?.resume(returning: true)
            try await Task.sleep(for: .milliseconds(50))
            #expect(calls.opened.isEmpty)
        }
    }

    @Test func aLockBeforeTheQuestionAsksNothing() async throws {
        try await check { s, calls in
            calls.answer = true
            s.view.inputLocked = { calls.locked }
            s.feed(link("ssh://host"))
            s.tick()
            s.click(col: 1.5, row: 0.5, .command)
            calls.locked = true
            try await Task.sleep(for: .milliseconds(50))
            #expect(calls.confirmed.isEmpty)
            #expect(calls.opened.isEmpty)
        }
    }

    @Test func refusesMalformed() async throws {
        try await check { s, calls in
            s.feed(link("https:/missing-host"))
            s.tick()
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.confirmed.isEmpty)
            #expect(calls.opened.isEmpty)
        }
    }

    @Test func onlyCompletedClickOnTheGridOpens() async throws {
        try await check { s, calls in
            s.feed(link("https://example.com"))
            s.tick()
            s.view.mouseDown(with: s.mouse(.leftMouseDown, col: 1.5, row: 0.5, .command))
            #expect(calls.opened.isEmpty)
            s.view.mouseDragged(with: s.mouse(.leftMouseDragged, col: 2.5, row: 0.5, .command))
            s.view.mouseUp(with: s.mouse(.leftMouseUp, col: 1.5, row: 0.5, .command))
            #expect(calls.opened.isEmpty)
            s.click(col: -s.view.padding / s.view.font.cellWidth / 2, row: 0.5, .command)
            #expect(calls.opened.isEmpty)
            s.view.mouseDown(with: s.mouse(.leftMouseDown, col: 1.5, row: 0.5, .command))
            s.feed("\u{1b}[2;1Hx")
            s.tick()
            s.view.mouseUp(with: s.mouse(.leftMouseUp, col: 1.5, row: 0.5, .command))
            #expect(calls.opened.isEmpty)
            s.view.mouseDown(with: s.mouse(.leftMouseDown, col: 1.5, row: 0.5, .command))
            s.view.mouseUp(with: s.mouse(.leftMouseUp, col: 2.5, row: 0.5, .command))
            #expect(calls.opened.isEmpty)
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.opened == ["https://example.com"])
        }
    }

    @Test func staleFrameNotRetried() async throws {
        try await check { s, calls in
            s.feed(link("https://a.example"))
            s.tick()
            s.feed("\u{1b}[H" + link("https://b.example"))
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.opened.isEmpty)
            s.tick()
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.opened == ["https://b.example"])
        }
    }

    @Test func originMoveCancels() async throws {
        try await check { s, calls in
            s.feed(link("https://example.com"))
            s.tick()
            s.view.mouseDown(with: s.mouse(.leftMouseDown, col: 1.5, row: 0.5, .command))
            let frame = s.view.frame
            s.view.setFrameOrigin(NSPoint(x: frame.minX + s.view.font.cellWidth * 3, y: frame.minY))
            #expect(s.view.frame.size == frame.size)
            s.view.mouseUp(with: s.mouse(.leftMouseUp, col: 1.5, row: 0.5, .command))
            #expect(calls.opened.isEmpty)
            s.click(col: 1.5, row: 0.5, .command)
            #expect(calls.opened == ["https://example.com"])
        }
    }
}
