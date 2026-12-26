// Keep secrets on the presenting window. Recheck the live Rust ticket before opening or copying.
import Foundation
import Observation
import RokanCore

public extension DevicePairing {
    var text: String { number + " " + key }
    var deadline: Date { Date(timeIntervalSince1970: TimeInterval(expires)) }
}

@MainActor @Observable public final class CloudStore {
    public private(set) var snapshot: CloudSnapshot
    public private(set) var pairing: DevicePairing?
    public private(set) var loginURL: URL?
    public let password = SecretBuffer()
    private let model: CloudModel
    @ObservationIgnored private var loginTicket: UInt64?
    @ObservationIgnored private var clearCopy: (@MainActor () -> Void)?

    #if canImport(RokanMock)
    private var sample = false

    public func previewAccount(signedIn: Bool, failed: Bool, code: String? = nil, restore: Bool = false, reminder: Bool = false) {
        let calendar = Calendar.current
        let now = Date.now
        let today = calendar.startOfDay(for: now)
        let backups = [(0, 13, 52, 24), (1, 21, 10, 24), (3, 9, 31, 23), (5, 18, 5, 22), (9, 11, 47, 21)]
            .map { days, hour, minute, size in
                let date = calendar.date(byAdding: .day, value: -days, to: today) ?? today
                let stamp = date.addingTimeInterval(TimeInterval(hour * 3600 + minute * 60))
                return CloudBackup(id: String(days), created: UInt64(stamp.timeIntervalSince1970),
                                   device: days == 3 ? "Mac mini" : "MacBook Pro", size: UInt64(size * 100_000), needsOldWords: days == 9)
            }
        let failure = failed ? CloudUploadFailure(
            at: backups[0].created, tooLarge: false, retryNumber: 2, retryAt: backups[0].created + 3600
        ) : nil
        var sample = model.snapshot()
        sample.signedIn = signedIn ? "ops@example.com" : nil
        sample.lastSuccess = signedIn ? UInt64(now.timeIntervalSince1970) - 180 : nil
        sample.lastError = failed ? L("ui-cloud-shot-timeout") : nil
        sample.uploadFailure = failure
        sample.backups = signedIn ? Array(backups.prefix(restore ? 4 : 5)) : []
        sample.showRecoveryReminder = reminder
        preview(sample, code: code, restore: restore)
    }

    public func preview(_ snapshot: CloudSnapshot, code: String? = nil, restore: Bool = false) {
        reset()
        sample = true
        self.snapshot = previewCloud(snapshot: snapshot)
        if let code {
            pairing = devicePairing(code: code, ticket: 0, expires: UInt64(Date.now.timeIntervalSince1970) + 582)
            self.snapshot.sheet = .addDevice
        } else if restore { self.snapshot.sheet = .restore }
    }
    #endif

    init(model: CloudModel, bridge: Bridge) {
        self.model = model
        snapshot = model.snapshot()
        bridge.on(.cloud) { [weak self] in self?.sync() }
    }

    private func reset() {
        clearCopy?()
        clearCopy = nil
        pairing = nil
        loginURL = nil
        loginTicket = nil
        password.clear()
    }

    private func sync() {
        #if canImport(RokanMock)
        if sample { return }
        #endif
        let next = model.snapshot()
        if next.sheet != snapshot.sheet || (loginTicket != nil && next.loginExpiresAt == nil) { reset() }
        if next != snapshot { snapshot = next }
    }

    public func open(_ sheet: CloudSheet, restore: Bool = false) {
        model.openSheet(sheet: sheet, restore: restore)
        sync()
    }

    public func close() {
        model.closeSheet()
        #if canImport(RokanMock)
        if sample {
            snapshot.sheet = nil
            reset()
        }
        #endif
        sync()
    }

    func clear() {
        #if canImport(RokanMock)
        sample = false
        #endif
        model.clearSheet()
        reset()
        sync()
    }

    public func hideWelcome() { model.hideWelcome(); sync() }
    public func hideRecoveryReminder() { model.hideRecoveryReminder(); sync() }
    public func recoveryReminderShown() {
        if let root = snapshot.recoveryReminder { model.recoveryReminderShown(root: root) }
    }

    public func retryLogin() { model.retryLogin(); sync() }
    public func expireLogin() { model.expireLogin(); sync() }

    public func copyLogin(to board: any Pasteboard) {
        guard let loginTicket, let address = model.loginUrl(ticket: loginTicket) else { return }
        clearCopy?()
        clearCopy = board.copyLocal(address)
    }

    public func beginLogin(opener: any URLOpener) {
        func open(_ ticket: UInt64) {
            guard let address = model.loginUrl(ticket: ticket), let url = URL(string: address) else { return }
            loginTicket = ticket
            loginURL = url
            model.loginOpened(ticket: ticket, ok: opener.open(url))
            sync()
        }
        if let loginTicket { return open(loginTicket) }
        guard let request = model.beginLogin(password: password.take()) else { return }
        sync()
        Task {
            if case .login(let ticket, _) = try? await request.wait() { open(ticket) }
            sync()
        }
    }

    public func finishLogin(_ url: URL, done: @escaping @MainActor () -> Void) {
        guard let request = model.acceptCallback(url: url.absoluteString) else { sync(); return }
        sync()
        Task {
            if case .done = try? await request.wait() { done() }
            sync()
        }
    }

    public func refresh() {
        #if canImport(RokanMock)
        if sample { return }
        #endif
        _ = model.refresh()
        sync()
    }

    public func signOut() { _ = model.signOut(); sync() }
    public func setAuto(_ on: Bool) { _ = model.setAuto(on: on); sync() }
    public func backup() { _ = model.backupNow(); sync() }
    public func delete(_ backup: CloudBackup) { _ = model.delete(backup: backup); sync() }

    public func addDevice() {
        guard let request = model.pairDevice(password: password.take()) else { return }
        sync()
        Task {
            if case .paired(let code) = try? await request.wait() {
                if model.pairingText(ticket: code.ticket) != nil { pairing = code }
                else { model.expirePairing(ticket: code.ticket) }
            }
            sync()
        }
    }

    public func copyPairing(_ code: DevicePairing, to board: any Pasteboard) {
        guard pairing == code else { return }
        #if canImport(RokanMock)
        if sample {
            guard model.snapshot().canOpenSheet, code.deadline > .now else { return }
            clearCopy?()
            clearCopy = board.copyLocal(code.text)
            return
        }
        #endif
        guard let text = model.pairingText(ticket: code.ticket) else { return }
        clearCopy?()
        clearCopy = board.copyLocal(text)
    }

    public func expirePairing(_ code: DevicePairing) {
        #if canImport(RokanMock)
        if sample && pairing == code { return close() }
        #endif
        model.expirePairing(ticket: code.ticket)
        sync()
    }
}
