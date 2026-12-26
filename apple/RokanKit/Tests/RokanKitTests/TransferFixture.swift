import RokanCore
import RokanKit
import Testing

extension Fixture {
    func opened(_ stores: Stores, host: String) async throws -> FilesPlace {
        let session = stores.sessions.connect(connection: host)
        try await waitUntil {
            stores.sessions.snapshot.sessions.first { $0.id == session }?.status == .connected
                && stores.files.session == session
        }
        #expect(await stores.files.open(session: session).message == nil)
        try await waitUntil { stores.files.snapshot.status == .ready }
        return try #require(stores.files.place)
    }

    func fileID(_ files: FilesStore, named name: String) throws -> String {
        try #require((0..<Int(files.snapshot.shown)).lazy.compactMap { files.row(at: $0) }.first { $0.name == name }).id
    }
}
