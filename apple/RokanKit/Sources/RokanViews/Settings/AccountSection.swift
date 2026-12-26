import RokanCore
import RokanKit
import SwiftUI

@MainActor extension CloudBackup {
    var badge: String? { needsOldWords ? L("ui-cloud-old-key") : nil }
    var date: String {
        _ = Labels.shared.language
        return AccountSection.time(created)
    }
    var source: String { device + " · " + date }
    func actionLabel(_ action: String) -> String { action + " " + source }
    var fileSize: String {
        _ = Labels.shared.language
        return fileBytes(n: size)
    }
}

struct CloudBackupLabel: View {
    let backup: CloudBackup
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            HStack(spacing: theme.spacing(2)) {
                Text(backup.date).font(Font(theme.font(.body)).weight(.medium)).foregroundStyle(theme.color(.textEmphasis))
                if let badge = backup.badge {
                    Text(badge).font(Font(theme.font(.small))).foregroundStyle(theme.color(.statusWarn))
                        .padding(.horizontal, theme.spacing(1))
                        .background(theme.color(.control), in: RoundedRectangle(cornerRadius: theme.spacing(1)))
                }
            }
            Text(verbatim: backup.device + " · " + backup.fileSize)
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

struct CloudBanner<Actions: View>: View {
    let text: String
    var detail: String?
    var symbol: Icon? = .warning
    @ViewBuilder let actions: () -> Actions
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            if let symbol {
                Image(icon: symbol).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(symbol == .check ? .statusOk : .statusWarn))
                    .accessibilityHidden(true)
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(text).font(Font(theme.font(.body)))
                if let detail { Text(detail).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)) }
            }
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            actions()
        }
        .padding(theme.spacing(3))
        .background(theme.color(.panel), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel)))
    }
}

struct CloudErrorAction: View {
    private func download() {
        if let url = URL(string: "https://rokan.dev/download") { _ = opener.open(url) }
    }

    let action: CloudAction?
    @Environment(\.urlOpener) private var opener
    @Environment(\.updates) private var updates

    var body: some View {
        if action == .checkUpdate {
            Button(L("ui-update-check")) {
                if let updates, case .unsupported = updates.state {
                    download()
                } else if let updates {
                    updates.check()
                } else {
                    download()
                }
            }
            .accessibilityIdentifier("cloud-check-update")
        } else if action == .account, let url = URL(string: "https://rokan.dev/account") {
            Button(L("ui-cloud-learn")) { _ = opener.open(url) }
        }
    }
}

struct AccountSection: View {
    var manage: () -> Void = {}
    @State private var restored: RestoreRecord?
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    private var store: CloudStore { app.cloud }
    private var theme: Theme { settings.theme }
    private var info: CloudSnapshot { store.snapshot }

    static func loginID(_ info: CloudSnapshot) -> String { info.signedIn == nil ? "ui-cloud-login" : "ui-cloud-signout" }

    static func time(_ seconds: UInt64) -> String {
        displayDate(seconds: Int64(clamping: seconds), style: .modified)
    }

    var body: some View {
        Group {
            if let restored, restoreVisible(record: restored, now: UInt64(Date.now.timeIntervalSince1970)) {
                RestoreBanner(flow: app.restore, record: restored) { self.restored = nil }
            }
            header.task {
                restored = app.restore.record
                store.refresh()
            }
            if info.accountActive, info.justSignedIn, let email = info.signedIn {
                CloudBanner(text: L("ui-cloud-welcome", ["email": email]),
                            detail: info.otherData ? L("ui-cloud-other-data") : nil, symbol: .check) {
                    if info.otherData { CloudRestoreButton() }
                }
                .task(id: info.welcomeSeconds) {
                    if let seconds = info.welcomeSeconds {
                        try? await Task.sleep(for: .seconds(seconds))
                        if !Task.isCancelled { store.hideWelcome() }
                    }
                }
                .onDisappear { store.hideWelcome() }
            }
            if info.accountActive || info.expired { status }
            if info.accountActive {
                backup
                SettingsGroup(titleID: "ui-cloud-history", hint: L("ui-cloud-five", ["n": String(info.backups.count + info.otherVaults.count)])) {
                    Text(L("ui-cloud-retention"))
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(theme.spacing(3)).frame(maxWidth: .infinity, alignment: .leading).background(theme.color(.panel))
                        .accessibilityIdentifier("cloud-retention")
                    history(info.backups, other: false)
                    if !info.otherVaults.isEmpty { history(info.otherVaults, other: true) }
                }
                SettingsGroup(titleID: "ui-cloud-devices") {
                    SettingRow(titleID: "ui-cloud-add", hintID: "ui-cloud-add-note", error: nil) {
                        Button { store.open(.addDevice) } label: { Label(L("ui-cloud-add-open"), icon: .plus) }
                            .disabled(!info.canAddDevice)
                            .accessibilityIdentifier("cloud-add-device")
                    }
                }
            }
            if let error = info.accountError {
                CloudBanner(text: error) { CloudErrorAction(action: info.problem == nil ? info.lastAction : info.problemAction) }
            }
            SettingsGroup(titleID: "ui-cloud-encryption") {
                SettingRow(titleID: "ui-cloud-method", hintID: "ui-cloud-method-note", error: nil) {
                    Text(L("ui-cloud-enabled")).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
                }
                SettingRow(titleID: "ui-cloud-recover", hintID: "ui-cloud-recover-note", error: nil) { EmptyView() }
            }
        }
    }

    private var header: some View {
        HStack(spacing: theme.spacing(3)) {
            if let email = info.signedIn {
                Text(verbatim: email.prefix(1).uppercased()).font(Font(theme.font(.body)).weight(.semibold))
                    .frame(width: CGFloat(theme.metrics.h32), height: CGFloat(theme.metrics.h32))
                    .background(theme.color(.selectionNav), in: Circle())
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                Text(info.signedIn ?? L("ui-cloud-signed-out"))
                    .font(Font(theme.font(.body)).weight(.semibold)).foregroundStyle(theme.color(.textEmphasis))
                if !info.expired {
                    Text(L(info.accountActive ? "ui-cloud-signed-in" : "ui-cloud-intro"))
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Button {
                if info.signedIn == nil { store.open(.login) } else { store.signOut() }
            } label: {
                HStack(spacing: theme.spacing(1)) {
                    if info.signedIn == nil { Image(icon: .globe).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true) }
                    Text(L(Self.loginID(info)))
                }
            }
            .buttonStyle(RokanButtonStyle(kind: info.signedIn == nil ? .secondary : .text))
            .disabled(info.signingOut)
            .accessibilityIdentifier("cloud-account-action")
        }
        .padding(theme.spacing(3))
        .background(theme.color(.panel), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel)))
    }

    private var backup: some View {
        SettingsGroup(titleID: "ui-cloud-backup") {
            SettingRow(titleID: "ui-cloud-auto", hintID: "ui-cloud-auto-note", error: nil) {
                Toggle(L("ui-cloud-auto"), isOn: Binding(get: { info.auto }, set: store.setAuto))
                    .toggleStyle(RokanToggle()).disabled(info.working)
            }
            SettingRow(titleID: "ui-cloud-last", error: nil) {
                Text(info.lastBackup).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textSecondary))
                Button { store.backup() } label: { Label(L("ui-cloud-now"), icon: .arrowClockwise) }
                    .disabled(info.backupDisabled)
                    .accessibilityIdentifier("cloud-backup-now")
            }
        }
    }

    @ViewBuilder private var status: some View {
        switch info.status {
        case .uploading:
            HStack {
                Spinner()
                Text(L("ui-cloud-uploading"))
            }
        case .expired:
            CloudBanner(text: L("ui-cloud-expired"), symbol: info.statusIcon) {
                Button { store.open(.login) } label: { Label(L("ui-cloud-sign-in-again"), icon: .globe) }
                    .disabled(!info.canOpenSheet).accessibilityIdentifier("cloud-relogin")
            }
        case .upgrade:
            CloudBanner(text: L("ui-cloud-upgrade"), detail: L("ui-cloud-upgrade-note"), symbol: info.statusIcon) {
                CloudErrorAction(action: .checkUpdate)
            }
        case .quota:
            let detail = info.quotaRetryAt.map { L("ui-cloud-quota-note", ["time": Self.time($0)]) }
            CloudBanner(text: L("ui-cloud-quota"), detail: detail, symbol: info.statusIcon) {
                Button(L("ui-cloud-manage"), action: manage)
            }
        case .failed:
            let reason = info.lastError ?? ""
            let summary = reason.unicodeScalars.last?.properties.isSentenceTerminal == true ? String(reason.dropLast()) : reason
            CloudBanner(text: L("ui-cloud-failure", ["reason": summary]), detail: info.retryNote, symbol: info.statusIcon) {
                CloudErrorAction(action: info.lastAction)
            }
        case .done, .off, .never:
            if info.upToDate {
                CloudBanner(text: L("ui-cloud-current"), symbol: info.statusIcon) {}
            } else if let last = info.lastSuccess {
                TimelineView(.periodic(from: .now, by: 60)) { _ in
                    CloudBanner(text: L("ui-cloud-done", ["time": relativeTime(seconds: Int64(clamping: last))]), symbol: info.statusIcon) {}
                }
            } else if !info.auto {
                CloudBanner(text: L("ui-cloud-off"), symbol: info.statusIcon) {}
            }
        }
    }

    @ViewBuilder private func history(_ rows: [CloudBackup], other: Bool) -> some View {
        Text(L(other ? "ui-cloud-other" : "ui-cloud-local"))
            .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            .padding(theme.spacing(3)).frame(maxWidth: .infinity, alignment: .leading).background(theme.color(.panel))
        if rows.isEmpty {
            Text(L("ui-cloud-empty")).padding(theme.spacing(3)).frame(maxWidth: .infinity, alignment: .leading)
        }
        ForEach(rows, id: \.id) { row in
            HStack(spacing: theme.spacing(2)) {
                CloudBackupLabel(backup: row)
                Button(L("ui-cloud-restore-row")) { app.restore.startCloud(row) }
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .accessibilityLabel(row.actionLabel(L("ui-cloud-restore-row")))
                IconButton(symbol: .trash, label: L("ui-cloud-delete"), action: { store.open(.delete(backup: row)) }, boxed: false)
                    .accessibilityLabel(row.actionLabel(L("ui-cloud-delete")))
            }
            .disabled(info.historyDisabled)
            .frame(minHeight: CGFloat(theme.metrics.h56))
            .padding(.horizontal, theme.spacing(3)).background(theme.color(.panel))
        }
    }
}

private struct RestoreBanner: View {
    let flow: RestoreFlow
    let record: RestoreRecord
    let hide: () -> Void
    @State private var problem: String?

    var body: some View {
        let source = [record.device, AccountSection.time(record.created)].compactMap { $0 }.joined(separator: " · ")
        CloudBanner(text: L("ui-cloud-restored", ["source": source]),
                    detail: record.undo == nil ? nil : L("ui-cloud-saved"), symbol: .check) {
            if record.undo != nil {
                Button(L("ui-cloud-undo")) { flow.undo() }
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .accessibilityIdentifier("restore-undo")
            }
            Button(L("ui-cloud-dismiss")) {
                do {
                    try flow.dismissRecord()
                    hide()
                } catch { problem = error.message }
            }
            .accessibilityIdentifier("restore-dismiss")
        }
        .task(id: record.at) {
            let expires = Date(timeIntervalSince1970: TimeInterval(restoreExpires(at: record.at)))
            do { try await Task.sleep(for: .seconds(expires.timeIntervalSinceNow)) } catch { return }
            hide()
        }
        if let problem { ErrorText(text: problem) }
    }
}

struct CloudDeleteSheet: View {
    let store: CloudStore
    let backup: CloudBackup
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title("ui-cloud-delete-title", theme: theme)
            Text(L("ui-cloud-delete-note", ["time": backup.date, "device": backup.device]))
            BackupText.problem(store.snapshot.problem, action: store.snapshot.problemAction, identifier: "cloud-delete-error")
            HStack {
                Spacer()
                Button(L("ui-cancel")) { store.close() }.keyboardShortcut(.defaultAction)
                Button(L("ui-delete"), role: .destructive) { store.delete(backup) }
                    .buttonStyle(RokanButtonStyle(kind: .danger))
            }
            .disabled(store.snapshot.working)
        }
        .padding(theme.spacing(4)).frame(width: CGFloat(theme.metrics.h32) * 14).floating()
    }
}
