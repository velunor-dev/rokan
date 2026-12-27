// Keep picker, scanner and input lifetimes on the window. Rust owns the inspection
// and validates each delayed result against its original presentation.
import Foundation
import Observation
import RokanCore
import UniformTypeIdentifiers

@MainActor @Observable public final class RestoreFlow {
    public static let fileExtension = "rokanbackup"
    public let password = SecretBuffer()
    public let words = SecretBuffer()
    public let pairing = SecretBuffer()
    public private(set) var snapshot: RestoreState
    private let app: RokanCore.App

    init(app: RokanCore.App, bridge: Bridge) {
        self.app = app
        snapshot = app.restoreState()
        bridge.on(.app) { [weak self] in self?.sync() }
    }

    private func clear() {
        password.clear()
        words.clear()
        pairing.clear()
    }

    private func sync() {
        #if canImport(RokanMock)
        if sample { return }
        #endif
        let next = app.restoreState()
        guard next != snapshot else { return }
        if next.presentation != snapshot.presentation || next.step != snapshot.step { clear() }
        snapshot = next
    }

    public var record: RestoreRecord? { app.restoreRecord() }
    public var wordsTicket: UInt64? { app.restoreState().wordsTicket }

    public func dismissRecord() throws { try app.dismissRestoreRecord() }

    public func start(picker: any FilePicker) {
        guard let ticket = app.beginPick() else { return }
        sync()
        Task {
            let types = UTType(filenameExtension: Self.fileExtension).map { [$0] } ?? []
            guard let path = await picker.pick(directory: false, types: types) else { return }
            app.inspectFile(ticket: ticket, path: path)
            sync()
        }
    }

    public func startCloud(_ backup: CloudBackup) {
        app.inspectCloud(backup: backup)
        sync()
    }

    public func undo() {
        app.inspectUndo()
        sync()
    }

    public func beginScan() -> UInt64? { app.beginScan() }

    public func finishScan(_ code: String?, ticket: UInt64) {
        guard app.finishScan(ticket: ticket, code: code) else { return }
        pairing.value = code ?? ""
        sync()
    }

    public func editPairing(_ code: String) {
        guard app.pairingEdited() else { return }
        pairing.value = code
        if snapshot.problem != nil { sync() }
    }

    public func claim() {
        guard let code = pairing.take() else { return }
        app.claimPairing(code: code)
        sync()
    }

    public func resetInput() {
        pairing.clear()
        words.clear()
        app.resetRestoreInput()
        sync()
    }

    public func submit() {
        app.submitRestore(ticket: snapshot.presentation, password: password.take(), words: words.value)
        sync()
    }

    public func confirm() {
        app.confirmRestore(ticket: snapshot.presentation, password: nil)
        sync()
    }

    public func close() {
        #if canImport(RokanMock)
        sample = false
        #endif
        clear()
        app.closeRestore()
        sync()
    }

    public func cancelPending() {
        app.cancelPending()
        sync()
    }

    #if canImport(RokanMock)
    private var sample = false

    func preview(_ state: RestoreState) {
        sample = true
        snapshot = state
    }

    public func previewCloud(current: Bool) {
        close()
        var state = snapshot
        state.cloudBackup = CloudBackup(id: "sample", created: 1, device: "MacBook Pro", size: 2_400_000, needsOldWords: false)
        state.step = .confirm(created: displayDate(seconds: 1, style: .modified), sameRoot: current, replacesData: current)
        state.preview = RestorePreview(device: "MacBook Pro", size: 2_400_000,
                                       backup: Counts(hosts: 12, keys: 4, secrets: 7, commands: 15, costs: 0),
                                       current: current ? Counts(hosts: 9, keys: 4, secrets: 5, commands: 15, costs: 6) : nil,
                                       changed: current ? [.hosts, .secrets, .costs] : [])
        preview(state)
    }
    #endif
}
