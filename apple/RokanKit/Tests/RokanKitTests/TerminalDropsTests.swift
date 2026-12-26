// Tests terminal drops and paste uploads across input, session and lock changes.
// Use private pasteboards and temporary scratch directories. Register image paths with mockLocal because
// the transfer mock sees its in-memory files independently of the image written to disk.
import AppKit
import RokanCore
import RokanKit
@testable import RokanTerminal
@testable import RokanViews
import Testing

@MainActor @Suite(.serialized) struct TerminalDropsTests {
    @MainActor final class Scene {
        let fixture: Fixture
        let stores: Stores
        let cache: TerminalViewCache
        let window: NSWindow
        let root: URL
        private(set) var scratched: [URL] = []
        private var outbound: [String: String] = [:]
        private var pasteboards: [NSPasteboard] = []

        var drops: TerminalDrops { cache.drops }
        var transfers: TransfersStore { stores.transfers }

        init() async throws {
            (fixture, stores) = try await Fixture.stores(Fixture.showcase)
            cache = TerminalViewCache(store: stores.sessions, transfers: stores.transfers, model: fixture.model, registry: ShortcutRegistry())
            window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.contentView = NSView()
            root = FileManager.default.temporaryDirectory.appending(path: "rokan-drops-\(UUID().uuidString)")
            try FileManager.default.createDirectory(at: root, withIntermediateDirectories: false)
            cache.drops.scratch = { [unowned self] in
                let dir = root.appending(path: UUID().uuidString)
                #expect(fixture.app.mockLocal(path: dir.appending(path: "pasted-image.png").path, size: 4))
                scratched.append(dir)
                return dir
            }
        }

        func close() {
            cache.prune(keeping: [])
            pasteboards.forEach { $0.releaseGlobally() }
            fixture.model.shutdown()
            try? FileManager.default.removeItem(at: root)
        }

        func session(_ id: String) -> SessionView? {
            stores.sessions.snapshot.sessions.first { $0.id == id }
        }

        func open(local: Bool = false) async throws -> (SessionView, TerminalView) {
            let id = local ? stores.sessions.openLocal() : stores.sessions.connect(connection: Fixture.Showcase.hosts[0])
            try await fixture.waitUntil { session(id)?.status == .connected }
            let session = try #require(session(id))
            let view = cache.view(for: session)
            view.frame = NSRect(x: 0, y: 0, width: 800, height: 480)
            window.contentView!.addSubview(view)
            _ = fixture.app.mockOutbound(session: id)
            return (session, view)
        }

        func typed(_ id: String) -> String {
            outbound[id, default: ""] += String(decoding: fixture.app.mockOutbound(session: id), as: UTF8.self)
            return outbound[id]!
        }

        func file(_ name: String) -> String {
            let path = root.appending(path: name).path
            #expect(fixture.app.mockLocal(path: path, size: 4))
            return path
        }

        func drop(_ paths: [String], on view: TerminalView) -> Bool {
            let info = DragInfo(paths.map { URL(fileURLWithPath: $0) as NSURL })
            pasteboards.append(info.draggingPasteboard)
            return view.performDragOperation(info)
        }

        func pasteboard() -> NSPasteboard {
            let pasteboard = NSPasteboard(name: .init("rokan-test-drops-\(UUID().uuidString)"))
            pasteboards.append(pasteboard)
            pasteboard.clearContents()
            return pasteboard
        }

        func arrived(_ count: Int) async throws {
            try await fixture.waitUntil { fixture.app.mockTransfers() == count && Int(transfers.snapshot.total) == count }
        }

        func step(_ index: Int, _ step: MockTransferStep) {
            #expect(fixture.app.mockTransferStep(index: UInt32(index), step: step))
        }

        func text(_ locals: [String]) throws -> String {
            try locals.map { local in
                let row = try #require(transfers.allRows.first { transfers.localPath($0.id) == local })
                return transfers.remotePath(row.id) + " "
            }.joined()
        }

        func done(_ count: Int) async throws {
            try await fixture.waitUntil { transfers.allRows.filter { $0.state == .done }.count == count }
        }
    }

    private static func image() -> NSBitmapImageRep {
        let rep = NSBitmapImageRep(
            bitmapDataPlanes: nil, pixelsWide: 2, pixelsHigh: 2, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
            isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0
        )!
        rep.setColor(.red, atX: 0, y: 0)
        return rep
    }

    private static let pngSignature = Data([0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A])

    @Test func droppedFilesAreUploadedAndTheirPathsTyped() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        #expect(s.fixture.app.mockFeed(session: session.id, bytes: Data("\u{1b}[?2004h".utf8)))
        let (a, b) = (s.file("a.txt"), s.file("b.txt"))
        #expect(s.drop([a, b], on: view))
        #expect(s.drops.note(for: session.id) == .sending)
        try await s.arrived(2)
        let text = try s.text([a, b])
        s.step(0, .done)
        try await s.done(1)
        #expect(s.typed(session.id).isEmpty)
        #expect(s.drops.note(for: session.id) == .sending)
        s.step(1, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == "\u{1b}[200~\(text)\u{1b}[201~" }
        #expect(!s.typed(session.id).contains("\r") && !s.typed(session.id).contains("\n"))
        #expect(s.drops.note(for: session.id) == nil)
    }

    @Test func aPastedImageIsUploaded() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let png = s.pasteboard()
        png.setData(Self.image().representation(using: .png, properties: [:]), forType: .png)
        view.pasteboard = png
        view.paste(nil)
        try await s.arrived(1)
        let first = try #require(s.scratched.last)
        let local = first.appending(path: "pasted-image.png").path
        #expect(s.transfers.localPath(try #require(s.transfers.pages(nil).first).id) == local)
        #expect(NSBitmapImageRep(data: try Data(contentsOf: URL(fileURLWithPath: local))) != nil)
        let text = try s.text([local])
        s.step(0, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == text }
        try await s.fixture.waitUntil { !FileManager.default.fileExists(atPath: first.path) }
        #expect(s.drops.note(for: session.id) == nil)

        let tiff = s.pasteboard()
        tiff.setData(Self.image().tiffRepresentation, forType: .tiff)
        view.pasteboard = tiff
        view.paste(nil)
        try await s.arrived(2)
        let second = try #require(s.scratched.last).appending(path: "pasted-image.png").path
        #expect(second != local)
        #expect(try Data(contentsOf: URL(fileURLWithPath: second)).prefix(8) == Self.pngSignature)
        let more = try s.text([second])
        s.step(1, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == text + more }

        let broken = s.pasteboard()
        broken.setData(Data([1, 2, 3]), forType: .png)
        view.pasteboard = broken
        view.paste(nil)
        try await s.fixture.waitUntil {
            if case .failed = s.drops.note(for: session.id) { return true }
            return false
        }
        #expect(s.transfers.snapshot.total == 2)
        #expect(s.fixture.app.mockTransfers() == 2)
        #expect(s.scratched.count == 3)
        #expect(!FileManager.default.fileExists(atPath: try #require(s.scratched.last).path))
        #expect(s.typed(session.id) == text + more)
    }

    @Test func textWinsOverAnImage() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let pasteboard = s.pasteboard()
        pasteboard.setString("hi", forType: .string)
        pasteboard.setData(Self.image().representation(using: .png, properties: [:]), forType: .png)
        view.pasteboard = pasteboard
        view.paste(nil)
        #expect(s.typed(session.id) == "hi")
        #expect(s.transfers.snapshot.total == 0)
        #expect(s.scratched.isEmpty)
        #expect(s.drops.note(for: session.id) == nil)
    }

    @Test func filesOnADisconnectedSessionShowTheReason() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let path = s.file("a.txt")
        #expect(s.fixture.app.mockDisconnect(session: session.id))
        try await s.fixture.waitUntil { s.session(session.id)?.status != .connected }
        let pasteboard = s.pasteboard()
        let item = NSPasteboardItem()
        item.setString(URL(fileURLWithPath: path).absoluteString, forType: .fileURL)
        item.setString("ls\n", forType: .string)
        pasteboard.writeObjects([item])
        #expect(!s.drops.accepts(pasteboard, session: session.id))
        view.pasteboard = pasteboard
        view.paste(nil)
        try await s.fixture.waitUntil { s.drops.note(for: session.id) == .failed(L("transfer-send-disconnected")) }
        #expect(s.typed(session.id).isEmpty)
        #expect(s.transfers.snapshot.total == 0)
        #expect(s.fixture.app.mockTransfers() == 0)
    }

    @Test func aLocalTerminalGetsEscapedLocalPaths() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open(local: true)
        #expect(s.drop(["/tmp/a b.txt"], on: view))
        #expect(s.typed(session.id).hasSuffix("/tmp/a\\ b.txt "))
        #expect(s.transfers.snapshot.total == 0)
        #expect(s.drops.note(for: session.id) == nil)
        let pasteboard = s.pasteboard()
        pasteboard.setData(Self.image().representation(using: .png, properties: [:]), forType: .png)
        #expect(!s.drops.take(pasteboard, into: view, pasted: true))
        #expect(s.scratched.isEmpty)
    }

    @Test func aFailedUploadShowsItsReasonAndTypesNothing() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let (a, b) = (s.file("a.txt"), s.file("b.txt"))
        #expect(s.drop([a], on: view))
        try await s.arrived(1)
        s.step(0, .failed)
        try await s.fixture.waitUntil { s.transfers.pages(nil).first?.state == .failed }
        let reason = try #require(s.transfers.pages(nil).first).status
        try await s.fixture.waitUntil { s.drops.note(for: session.id) == .failed(reason) }
        #expect(s.typed(session.id).isEmpty)

        #expect(s.drop([b], on: view))
        try await s.arrived(2)
        let text = try s.text([b])
        s.step(1, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == text }
        #expect(s.drops.note(for: session.id) == .failed(reason))
        s.drops.dismiss(session.id)
        #expect(s.drops.note(for: session.id) == nil)

        let unregistered = s.root.appending(path: "unregistered.txt").path
        let refused = try #require(await s.transfers.send(session: session.id, epoch: session.epoch, local: [unregistered]).message)
        #expect(s.drop([unregistered], on: view))
        try await s.fixture.waitUntil { s.drops.note(for: session.id) == .failed(refused) }
        #expect(s.transfers.snapshot.total == 2)
        #expect(s.typed(session.id) == text)
    }

    @Test func aChangedTerminalGetsAButtonInstead() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let id = session.id
        let (a, b, c, d, e) = (s.file("a.txt"), s.file("b.txt"), s.file("c.txt"), s.file("d.txt"), s.file("e.txt"))

        #expect(s.drop([a], on: view))
        try await s.arrived(1)
        view.sendText("x")
        let text = try s.text([a])
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.typed(id) == "x")
        s.drops.insert(id)
        #expect(s.typed(id) == "x" + text)
        #expect(s.drops.note(for: id) == nil)

        #expect(s.drop([b], on: view))
        try await s.arrived(2)
        let disconnected = try s.text([b])
        #expect(s.fixture.app.mockDisconnect(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status != .connected }
        s.step(1, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.fixture.app.mockReconnected(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status == .connected }
        #expect(s.typed(id) == "x" + text)
        s.drops.insert(id)
        #expect(s.typed(id) == "x" + text + disconnected)
        #expect(s.drops.note(for: id) == nil)

        #expect(s.drop([c], on: view))
        try await s.arrived(3)
        let reopened = try s.text([c])
        let generation = try #require(s.session(id)).generation
        #expect(s.fixture.app.mockExit(session: id))
        try await s.fixture.waitUntil {
            if case .exited = s.session(id)?.status { return true }
            return false
        }
        #expect(s.stores.sessions.reconnect(session: id) == nil)
        try await s.fixture.waitUntil { s.session(id)?.generation == generation + 1 && s.session(id)?.status == .connected }
        #expect(s.cache.view(for: try #require(s.session(id))) === view)
        _ = s.fixture.app.mockOutbound(session: id)
        s.step(2, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.fixture.app.mockOutbound(session: id).isEmpty)
        s.drops.insert(id)
        #expect(String(decoding: s.fixture.app.mockOutbound(session: id), as: UTF8.self) == reopened)
        #expect(s.drops.note(for: id) == nil)

        #expect(s.drop([d], on: view))
        try await s.arrived(4)
        view.sendText("y")
        s.step(3, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        s.drops.dismiss(id)
        #expect(s.drops.note(for: id) == nil)
        s.drops.insert(id)
        #expect(String(decoding: s.fixture.app.mockOutbound(session: id), as: UTF8.self) == "y")

        #expect(s.drop([e], on: view))
        try await s.arrived(5)
        #expect(s.fixture.app.mockDisconnect(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status != .connected }
        #expect(s.fixture.app.mockReconnected(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status == .connected }
        s.step(4, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.fixture.app.mockOutbound(session: id).isEmpty)
    }

    @Test func aLockDuringTheUploadGetsAButtonInstead() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let id = session.id
        let a = s.file("a.txt")
        try await s.fixture.app.setPassword(current: nil, newPassword: "pw")
        #expect(s.drop([a], on: view))
        try await s.arrived(1)
        let text = try s.text([a])
        await s.fixture.model.lockApp()
        try await s.fixture.waitUntil { s.fixture.model.lock.locked }
        await s.fixture.model.unlock(password: "pw")
        try await s.fixture.waitUntil { !s.fixture.model.lock.locked }
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.typed(id).isEmpty)
        s.drops.insert(id)
        #expect(s.typed(id) == text)
    }

    @Test func quickInputPreventsAutomaticUploadInsertion() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        #expect(s.drop([s.file("a.txt")], on: view))
        try await s.arrived(1)
        #expect(view.insert("df -h", userInput: true))
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: session.id) == .ready }
        #expect(s.typed(session.id) == "df -h")
    }

    @Test func inputFromElsewhereAlsoCounts() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let id = session.id
        #expect(s.drop([s.file("a.txt")], on: view))
        try await s.arrived(1)
        #expect(s.stores.commands.commands.send(session: id, line: "vi", click: .execute).sent)
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.typed(id) == "vi\r")
    }

    @Test func twoUploadsFinishInEitherOrder() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let (a, b) = (s.file("a.txt"), s.file("b.txt"))
        #expect(s.drop([a], on: view))
        try await s.arrived(1)
        #expect(s.drop([b], on: view))
        try await s.arrived(2)
        let (first, second) = (try s.text([a]), try s.text([b]))
        s.step(1, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == second }
        #expect(s.drops.note(for: session.id) == .sending)
        s.step(0, .done)
        try await s.fixture.waitUntil { s.typed(session.id) == second + first }
        #expect(s.drops.note(for: session.id) == nil)
    }

    @Test func aClosedSessionStillCleansUpItsImage() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let png = s.pasteboard()
        png.setData(Self.image().representation(using: .png, properties: [:]), forType: .png)
        view.pasteboard = png
        view.paste(nil)
        try await s.arrived(1)
        let dir = try #require(s.scratched.last)
        s.stores.sessions.closeSession(session: session.id)
        try await s.fixture.waitUntil { s.cache.cached(session.id) == nil }
        #expect(view.closes == 1)
        #expect(s.drops.note(for: session.id) == nil)
        s.step(0, .done)
        try await s.fixture.waitUntil { !FileManager.default.fileExists(atPath: dir.path) }
        #expect(s.drops.note(for: session.id) == nil)
    }

    @Test func thePathGoesToTheTerminalThatTookTheDrop() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (a, viewA) = try await s.open()
        let (b, viewB) = try await s.open()
        let path = s.file("a.txt")
        #expect(s.drop([path], on: viewA))
        #expect(s.window.firstResponder === viewA)
        try await s.arrived(1)
        let text = try s.text([path])
        s.stores.sessions.focus(session: b.id)
        #expect(s.window.makeFirstResponder(viewB))
        try await s.fixture.waitUntil { s.stores.sessions.focusedSession?.id == b.id }
        #expect(s.window.firstResponder === viewB)
        s.step(0, .done)
        try await s.fixture.waitUntil { s.typed(a.id) == text }
        #expect(s.typed(b.id).isEmpty)
    }

    @Test func aDropNeverUploadsAnImage() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let pasteboard = s.pasteboard()
        pasteboard.setData(Self.image().representation(using: .png, properties: [:]), forType: .png)
        #expect(!s.drops.take(pasteboard, into: view, pasted: false))
        #expect(s.transfers.snapshot.total == 0)
        #expect(s.fixture.app.mockTransfers() == 0)
        #expect(s.drops.note(for: session.id) == nil)
        #expect(s.scratched.isEmpty)
        #expect(try FileManager.default.contentsOfDirectory(atPath: s.root.path).isEmpty)
    }

    @Test func insertWithNothingPendingWritesNothing() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let id = session.id
        #expect(s.fixture.app.mockFeed(session: id, bytes: Data("\u{1b}[?2004h".utf8)))
        s.drops.insert(id)
        #expect(s.typed(id).isEmpty)

        #expect(s.drop([s.file("a.txt")], on: view))
        try await s.arrived(1)
        view.sendText("x")
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        s.drops.dismiss(id)
        #expect(s.drops.note(for: id) == nil)
        s.drops.insert(id)
        #expect(s.typed(id) == "x")
    }

    @Test func insertPathWaitsForAConnection() async throws {
        let s = try await Scene()
        defer { s.close() }
        let (session, view) = try await s.open()
        let id = session.id
        let path = s.file("a.txt")
        #expect(s.drop([path], on: view))
        try await s.arrived(1)
        view.sendText("x")
        let text = try s.text([path])
        s.step(0, .done)
        try await s.fixture.waitUntil { s.drops.note(for: id) == .ready }
        #expect(s.typed(id) == "x")
        #expect(s.fixture.app.mockDisconnect(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status != .connected }
        s.drops.insert(id)
        #expect(s.typed(id) == "x")
        #expect(s.drops.note(for: id) == .ready)
        #expect(s.fixture.app.mockReconnected(session: id))
        try await s.fixture.waitUntil { s.session(id)?.status == .connected }
        s.drops.insert(id)
        #expect(s.typed(id) == "x" + text)
        #expect(s.drops.note(for: id) == nil)
    }
}
