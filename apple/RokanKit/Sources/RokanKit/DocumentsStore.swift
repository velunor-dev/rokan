// Remote text files opened in the built-in editor. Each window holds its document. They share one notice, because Bridge
// keeps a callback for good.
import Observation
import RokanCore

@MainActor public final class DocumentsStore: Observable {
    private let documents: Documents
    public var changed: @MainActor () -> Void = {}

    public init(documents: Documents, bridge: Bridge) {
        self.documents = documents
        bridge.on(.documents) { [weak self] in self?.changed() }
    }

    public func open(at place: FilesPlace, row: String) -> Result<Document, StoreError> {
        Result { try documents.open(place: place, row: row) }.mapError { StoreError($0) }
    }
}
