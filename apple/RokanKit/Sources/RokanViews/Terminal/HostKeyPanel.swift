// Host-key failure panel and per-session banner state. Unknown keys require a fresh connection and first-seen
// prompt. Offer replacement or trust only inside details when Rust authorizes that action for the issue kind.
// OpenSSH file mismatches must be fixed externally. Revoked and undecidable keys have no override here.
//
// Bind expanded details to the session and issue number. Resolve only the displayed issue. Keep progress and
// errors per session so reused panes cannot inherit another session's action or hide a stale resolution failure.
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class BannerModel {
    enum Action {
        case replace, trust, reconnect
    }

    private var open: String?
    private var failures: [String: String] = [:]
    private var running: [String: Action] = [:]

    static func hasDetails(_ issue: HostKeyIssue) -> Bool {
        issue.kind == .mismatch || issue.kind == .certAuthority
    }

    private static func key(_ session: String, _ issue: HostKeyIssue) -> String {
        "\(session)#\(issue.issue)"
    }

    func failure(for session: String) -> String? {
        failures[session]
    }

    func busy(for session: String) -> Action? {
        running[session]
    }

    func expanded(session: String, issue: HostKeyIssue) -> Bool {
        open == Self.key(session, issue)
    }

    func toggleDetails(session: String, issue: HostKeyIssue) {
        open = expanded(session: session, issue: issue) ? nil : Self.key(session, issue)
    }

    func action(_ issue: HostKeyIssue, session: String) -> Action? {
        let offered: Action? =
            switch (issue.kind, issue.action) {
            case (.unknown, _): .reconnect
            case (.mismatch, .replace?): .replace
            case (.certAuthority, .trust?): .trust
            default: nil
            }
        guard let offered, offered == .reconnect || expanded(session: session, issue: issue) else { return nil }
        return offered
    }

    func perform(_ action: Action, session: String, issue: UInt64, store: SessionsStore) async {
        await run(action, session: session) {
            switch action {
            case .reconnect: store.reconnect(session: session)
            case .replace, .trust: await store.resolveHostKey(session: session, issue: issue).message
            }
        }
    }

    func run(_ action: Action, session: String, _ work: () async -> String?) async {
        running[session] = action
        failures[session] = nil
        let failure = await work()
        running[session] = nil
        failures[session] = failure
    }
}

struct HostKeyPanel: View {
    let session: SessionView
    let issue: HostKeyIssue
    let store: SessionsStore
    let model: BannerModel
    @Environment(SettingsStore.self) private var settings

    @State private var problem: String?

    private var prefix: String { "hostkey-\(session.id)" }

    private func close() {
        if model.expanded(session: session.id, issue: issue) {
            model.toggleDetails(session: session.id, issue: issue)
        }
    }

    var body: some View {
        let theme = settings.theme
        let expanded = model.expanded(session: session.id, issue: issue)
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            HStack(spacing: theme.spacing(2)) {
                Text(issue.state)
                    .foregroundStyle(theme.color(.text))
                    .accessibilityIdentifier("\(prefix)-state")
                Text(verbatim: "\(issue.hop) \(issue.host):\(issue.port)")
                    .foregroundStyle(theme.color(.textSecondary))
                Spacer(minLength: 0)
                if BannerModel.hasDetails(issue) {
                    Button(L("ui-host-key-review")) { model.toggleDetails(session: session.id, issue: issue) }
                        .accessibilityIdentifier("\(prefix)-details")
                }
                if model.action(issue, session: session.id) == .reconnect {
                    button(.reconnect, titleID: "ui-reconnect", icon: .arrowClockwise)
                }
            }
            .lineLimit(1)
            .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
            if !BannerModel.hasDetails(issue) {
                Text(issue.fingerprint)
                    .font(Font(theme.font(.mono)))
                    .textSelection(.enabled)
                    .accessibilityIdentifier("\(prefix)-presented")
            }
            if let failure = model.failure(for: session.id) {
                ErrorText(text: failure).accessibilityIdentifier("\(prefix)-error")
            }
        }
        .font(Font(theme.font(.body)))
        .padding(theme.spacing(2))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.color(.panel))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier(prefix)
        .onChange(of: store.focusedSession?.id == session.id && BannerModel.hasDetails(issue), initial: true) { _, focused in
            if focused && !expanded { model.toggleDetails(session: session.id, issue: issue) }
        }
        .sheet(isPresented: Binding(get: { expanded }, set: { if !$0 { close() } })) {
            details
        }
    }

    private var details: some View {
        let changed = issue.kind == .mismatch
        let action = model.action(issue, session: session.id)
        return FormDialog(title: changed ? L("ui-hostkey-changed-title") : issue.state, close: close) {
            if changed {
                Text(L("ui-hostkey-changed-note", ["name": issue.hop]))
                Text(issue.state).foregroundStyle(settings.theme.color(.textSecondary))
            } else {
                Text(issue.hop)
            }
            FingerprintField(label: L("ui-login-address"), value: "\(issue.host):\(issue.port)", identifier: "\(prefix)-address")
            if !issue.known.isEmpty {
                SavedFingerprints(issue: issue, prefix: prefix)
            }
            FingerprintField(label: FingerprintField.title("ui-hostkey-presented", issue.algorithm),
                             value: issue.fingerprint, identifier: "\(prefix)-presented")
            if let error = problem ?? model.failure(for: session.id) { ErrorText(text: error) }
        } actions: {
            EditConnectionButton(connection: issue.connection, problem: $problem, close: close)
                .buttonStyle(RokanButtonStyle(kind: .text))
            Spacer()
            Button(L("ui-cancel"), action: close)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(.defaultAction)
            if action == .replace {
                button(.replace, titleID: "ui-hostkey-replace", icon: nil)
                    .buttonStyle(RokanButtonStyle(kind: .danger))
            } else if action == .trust {
                button(.trust, titleID: "ui-hostkey-trust", icon: nil)
                    .buttonStyle(RokanButtonStyle(kind: .secondary))
            }
        }
    }

    private func button(_ action: BannerModel.Action, titleID: String, icon: Icon?) -> some View {
        let busy = model.busy(for: session.id)
        return ActionButton(
            titleID, icon: icon, identifier: "\(prefix)-\(action)", busy: busy == action,
            error: model.failure(for: session.id).map { _ in "" }
        ) {
            Task { await model.perform(action, session: session.id, issue: issue.issue, store: store) }
        }
        .disabled(busy != nil)
    }
}

private struct SavedFingerprints: View {
    let issue: HostKeyIssue
    let prefix: String
    @Environment(KeysStore.self) private var keys

    var body: some View {
        ForEach(Array(issue.known.enumerated()), id: \.offset) { index, key in
            let saved = keys.snapshot.knownHosts.first {
                key.source == "Rokan" && $0.host == issue.host && $0.port == issue.port && $0.fingerprint == key.fingerprint
            }
            let title = saved.map { FingerprintField.title("ui-hostkey-known", $0.algorithm) } ?? L("ui-hostkey-known")
            let date = saved.map { " · " + L("ui-hostkey-saved", ["date": $0.added]) } ?? ""
            FingerprintField(label: "\(title) · \(key.source)\(date)", value: key.fingerprint, identifier: "\(prefix)-known-\(index)")
        }
        .task { if issue.known.contains(where: { $0.source == "Rokan" }) { await keys.reload() } }
    }
}
