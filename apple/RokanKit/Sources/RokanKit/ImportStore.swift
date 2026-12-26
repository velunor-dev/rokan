// Read the live work state before closing or quitting, even before Bridge delivers a snapshot.
// commit asks again when other access keys reach the target by the time of the write. The caller can still stop the
// import after each answer, by ready.
import Observation
import RokanCore

@MainActor @Observable public final class ImportStore: SnapshotStore<ImportSnapshot>, SnapshotModel, FailingStore {
    public let importer: any ImportProtocol
    public internal(set) var error: String?
    public var busy: Bool { importer.busy() }

    public init(importer: any ImportProtocol, bridge: Bridge) {
        self.importer = importer
        super.init(bridge, .import, read: importer.state)
    }

    @discardableResult public func begin() async -> Result<Void, StoreError> {
        error = nil
        return await attempt { try await importer.begin() }
    }

    @discardableResult public func read(kind: SourceKind, path: String?) async -> Result<Void, StoreError> {
        error = nil
        do {
            guard let request = try importer.beginRead(kind: kind, path: path) else {
                refresh()
                return .success(())
            }
            return await attempt { try await request.finish() }
        } catch {
            refresh()
            return .failure(StoreError(error))
        }
    }

    public func setSelected(index: UInt32, on: Bool) {
        run { try importer.setSelected(index: index, on: on) }
    }

    public func selectAll(on: Bool) {
        run { importer.selectAll(on: on) }
    }

    public func overwriteDuplicates(on: Bool) {
        run { importer.overwriteDuplicates(on: on) }
    }

    public func setKeyImport(index: UInt32, import enabled: Bool) {
        run { try importer.setKeyImport(index: index, import: enabled) }
    }

    public func setPassphrase(index: UInt32, passphrase: String?) {
        run { try importer.setPassphrase(index: index, passphrase: passphrase) }
    }

    public func commit(target: ImportTarget, using prompt: any Confirmer, ready: () -> Bool) async {
        error = nil
        do {
            while true {
                let question = try await importer.approval(target: target)
                if let text = question?.text, await !prompt.confirm(Confirmation(
                    title: text.title, message: text.message, action: text.action, cancel: L("ui-cancel"), identifier: "ai-import"
                )) { return }
                guard ready() else { return }
                let ticket = try importer.beginCommit(target: target, approval: question?.approval)
                let result = await attempt { try await importer.finishCommit(ticket: ticket) }
                guard case .failure(let error) = result, case .unapproved = error.kind else { return }
            }
        } catch {
            refresh()
            self.error = error.message
        }
    }

    @discardableResult public func close(form: UInt64? = nil) -> Bool {
        run { importer.close(form: form ?? snapshot.form) }!
    }

    public func dismiss(form: UInt64) {
        importer.dismiss(form: form)
        refresh()
    }

    public func settled() async { await importer.settled() }
}
