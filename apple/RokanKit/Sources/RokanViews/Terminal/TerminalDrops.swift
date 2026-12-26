// Terminal attachments. Drops require file URLs and a connected session. For paste, prefer paths over text and
// text over images. Escape local paths through typedPaths. Read image bytes on the main thread and encode off it.
//
// Capture the epoch before staging so Rust can reject an upload across reconnects. Automatic insertion also
// requires the original live view, a connected session with matching generation and epoch, unchanged lock
// generation and unchanged terminal input count, including sync and command-bar input. Otherwise keep the text
// pending for explicit insertion. On insertion, clear it only once bytes queue. Clean up successful image uploads
// even when the session was pruned.
// shortcut: a pasted image whose upload did not finish stays in the temporary directory so the row can be retried,
// until the system clears it; remove it when its row leaves the queue if that ever matters
import AppKit
import Observation
import RokanCore
import RokanKit
import RokanTerminal

@MainActor @Observable final class TerminalDrops: TerminalAttachments {
    enum Note: Equatable {
        case sending, ready, failed(String)
    }

    private struct State {
        weak var view: TerminalView?
        var sending = 0
        var pending: [String] = []
        var failure: String?
    }

    @ObservationIgnored var scratch: @MainActor () -> URL = {
        FileManager.default.temporaryDirectory.appending(path: "rokan-paste-\(UUID().uuidString)")
    }
    private let sessions: SessionsStore
    private let transfers: TransfersStore
    private let model: AppModel
    private var states: [String: State] = [:]

    init(sessions: SessionsStore, transfers: TransfersStore, model: AppModel) {
        self.sessions = sessions
        self.transfers = transfers
        self.model = model
    }

    func accepts(_ pasteboard: NSPasteboard, session: String) -> Bool {
        !Self.paths(pasteboard).isEmpty && sessions.snapshot.sessions.contains { $0.id == session && $0.status == .connected }
    }

    func take(_ pasteboard: NSPasteboard, into view: TerminalView, pasted: Bool) -> Bool {
        let paths = Self.paths(pasteboard)
        guard let session = sessions.snapshot.sessions.first(where: { $0.id == view.sessionID }),
              pasted || (!paths.isEmpty && session.status == .connected)
        else { return false }
        if case .local = session.target {
            guard !paths.isEmpty, session.status == .connected else { return false }
            do {
                view.insert(try typedPaths(paths: paths))
            } catch {
                states[session.id, default: State()].failure = error.message
            }
            return true
        }
        if !paths.isEmpty {
            upload(session, into: view, paths: paths)
            return true
        }
        guard pasteboard.string(forType: .string) == nil,
              let image = pasteboard.data(forType: .png) ?? pasteboard.data(forType: .tiff)
        else { return false }
        upload(session, into: view, image: image)
        return true
    }

    func note(for session: String) -> Note? {
        guard let state = states[session] else { return nil }
        if let failure = state.failure { return .failed(failure) }
        if !state.pending.isEmpty { return .ready }
        return state.sending > 0 ? .sending : nil
    }

    func dismiss(_ session: String) {
        if states[session]?.failure != nil {
            states[session]?.failure = nil
        } else {
            states[session]?.pending = []
        }
    }

    func insert(_ session: String) {
        guard sessions.snapshot.sessions.contains(where: { $0.id == session && $0.status == .connected }),
              let state = states[session], !state.pending.isEmpty, let view = state.view, view.insert(state.pending.joined())
        else { return }
        states[session]?.pending = []
    }

    func prune(keeping sessions: Set<String>) {
        for id in states.keys where !sessions.contains(id) {
            states[id] = nil
        }
    }

    private func upload(_ session: SessionView, into view: TerminalView, paths: [String] = [], image: Data? = nil) {
        let (id, generation, epoch, typed, lock) = (session.id, session.generation, session.epoch, view.typed, model.lockGeneration)
        let dir = image.map { _ in scratch() }
        states[id, default: State()].sending += 1
        states[id]?.view = view
        Task { [weak view] in
            var local = paths
            if let image, let dir {
                do {
                    local = [try await Task.detached { try Self.write(image, in: dir) }.value]
                } catch {
                    states[id]?.sending -= 1
                    states[id]?.failure = error.localizedDescription
                    return
                }
            }
            let result = await transfers.send(session: id, epoch: epoch, local: local)
            if case .success = result, let dir { try? FileManager.default.removeItem(at: dir) }
            guard states[id] != nil else { return }
            states[id]?.sending -= 1
            switch result {
            case .failure(let error):
                states[id]?.failure = error.message
            case .success(let text):
                let now = sessions.snapshot.sessions.first { $0.id == id }
                if let view, now?.status == .connected, now?.generation == generation, now?.epoch == epoch,
                   model.lockGeneration == lock, view.typed == typed, view.insert(text) { return }
                states[id]?.pending.append(text)
            }
        }
    }

    private static func paths(_ pasteboard: NSPasteboard) -> [String] {
        let urls = pasteboard.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL]
        return urls?.map(\.path) ?? []
    }

    nonisolated private static func write(_ data: Data, in dir: URL) throws -> String {
        guard let png = NSBitmapImageRep(data: data)?.representation(using: .png, properties: [:]) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: false)
        let file = dir.appending(path: "pasted-image.png")
        do {
            try png.write(to: file)
        } catch {
            try? FileManager.default.removeItem(at: dir)
            throw error
        }
        return file.path
    }
}
