// Authentication prompts and banners. Answer the rendered prompt ID so Rust can reject a stale response
// without consuming the next prompt. Nil cancels password and keyboard challenges. The presenter can refresh
// before bridge delivery to obtain the current front.
import Observation
import RokanCore

@MainActor @Observable public final class PromptsStore: SnapshotStore<PromptsSnapshot>, FailingStore {
    public let prompts: any PromptsProtocol
    public internal(set) var error: String?

    public init(prompts: any PromptsProtocol, bridge: Bridge) {
        self.prompts = prompts
        super.init(bridge, .prompts, read: prompts.state)
    }

    public func refresh() { updateSnapshot() }

    public func answerHostKey(id: UInt64, accept: Bool) {
        run { try prompts.answerHostKey(id: id, accept: accept) }
    }

    public func answerPassword(id: UInt64, password: String?) {
        run { try prompts.answerPassword(id: id, password: password) }
    }

    public func answerKeyboard(id: UInt64, answers: [String]?) {
        run { try prompts.answerKeyboard(id: id, answers: answers) }
    }

    public func cancelAll() {
        run { prompts.cancelAll() }
    }

    public func dismissBanner(_ banner: BannerView) {
        run { prompts.dismissBanner(connection: banner.connection, hop: banner.hop) }
    }
}
