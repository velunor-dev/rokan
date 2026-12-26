// Rust owns the ticket and continuation. Recheck the lock on the main actor before
// presenting a prompt that may have been returned just before the app locked.
import RokanCore

public extension RevokeStep {
    var failure: String? {
        if case .failed(let message) = self { return message }
        return nil
    }
}

@MainActor public struct RevokeFlow {
    let keys: KeysStore
    let model: AppModel
    let confirmer: any Confirmer

    public init(keys: KeysStore, app: AppModel, confirmer: any Confirmer) {
        self.keys = keys
        model = app
        self.confirmer = confirmer
    }

    public func revoke(connection: String, deployment: String, label: String) async -> RevokeStep {
        let step = model.app.beginRevoke(connection: connection, deployment: deployment, label: label)
        return await present(step, generation: model.lockGeneration)
    }

    public func delete(_ target: DeleteTarget) async -> RevokeStep {
        let generation = model.lockGeneration
        return await present(model.app.beginDelete(target: target), generation: generation)
    }

    private func present(_ initial: RevokeStep, generation: UInt64) async -> RevokeStep {
        defer { keys.refresh() }
        var step = initial
        while case .ask(let prompt) = step {
            model.syncLock()
            guard model.lockGeneration == generation else { return .cancelled }
            let answer = await confirmer.ask(Confirmation(prompt))
            step = await model.app.answerRevoke(ticket: prompt.ticket, answer: answer)
        }
        model.syncLock()
        return model.lockGeneration == generation ? step : .cancelled
    }
}
