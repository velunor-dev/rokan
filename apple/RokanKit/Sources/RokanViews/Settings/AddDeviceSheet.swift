// Reuse the recovery QR renderer and the injected browser and pasteboard services.
// The QR payload and the copied text contain the same complete, single-use pairing code.
import RokanCore
import RokanKit
import SwiftUI

struct CloudLoginSheet: View {
    let store: CloudStore
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var board
    @Environment(\.urlOpener) private var opener

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title("ui-cloud-login-title", theme: theme)
            if store.snapshot.finishingLogin {
                HStack {
                    Spinner()
                    BackupText.paragraph("ui-cloud-finishing", theme: theme)
                }
            } else if store.snapshot.timedOut {
                Label(L("ui-cloud-timeout"), icon: .warning).foregroundStyle(theme.color(.statusWarn))
                BackupText.paragraph("ui-cloud-timeout-note", theme: theme)
            } else if store.loginURL != nil {
                HStack {
                    Spinner()
                    BackupText.paragraph("ui-cloud-wait", theme: theme)
                }
                if let deadline = store.snapshot.loginExpiresAt {
                    SecondClock { now in
                        Text(cloudRemaining(expiry: deadline, at: UInt64(now.timeIntervalSince1970)))
                    }
                }
                if store.snapshot.showWaitNote {
                    Text(L("ui-cloud-wait-note")).foregroundStyle(theme.color(.textTertiary))
                }
            } else if app.lock.password {
                BackupText.paragraph("ui-cloud-login-password", theme: theme)
                TextInput("ui-lock-password", text: Bindable(store.password).value, identifier: "cloud-login-password", secure: true, focusOnAppear: true)
            } else if store.snapshot.working { Spinner() }
            BackupText.problem(store.snapshot.problem, action: store.snapshot.problemAction, identifier: "cloud-login-error")
            HStack {
                if store.loginURL != nil {
                    Button { store.copyLogin(to: board) } label: { Label(L("ui-cloud-copy-link"), icon: .copy) }
                        .buttonStyle(RokanButtonStyle(kind: .text))
                }
                Spacer()
                if store.loginURL != nil {
                    Button(L("ui-cloud-reopen")) { store.beginLogin(opener: opener) }
                        .buttonStyle(RokanButtonStyle(kind: .text))
                }
                Button(L("ui-cancel")) { store.close() }.keyboardShortcut(.cancelAction)
                    .disabled(store.snapshot.finishingLogin)
                if store.snapshot.timedOut {
                    Button(L("ui-cloud-restart-login")) {
                        store.retryLogin()
                        if !app.lock.password { store.beginLogin(opener: opener) }
                    }
                    .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                } else if store.loginURL == nil && !store.snapshot.finishingLogin {
                    Button(L("ui-continue")) { store.beginLogin(opener: opener) }
                        .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                        .disabled(store.snapshot.working || (app.lock.password && store.password.value.isEmpty))
                }
            }
        }
        .padding(theme.spacing(4)).frame(width: CGFloat(theme.metrics.h32) * 14).floating()
        .interactiveDismissDisabled(store.snapshot.finishingLogin)
        .task(id: store.snapshot.loginExpiresAt) {
            guard let deadline = store.snapshot.loginExpiresAt else { return }
            let remaining = Date(timeIntervalSince1970: TimeInterval(deadline)).timeIntervalSinceNow
            if remaining > 0 { try? await Task.sleep(for: .seconds(remaining)) }
            if !Task.isCancelled && store.snapshot.loginExpiresAt == deadline { store.expireLogin() }
        }
        .task {
            if !app.lock.password && !store.snapshot.timedOut && store.loginURL == nil { store.beginLogin(opener: opener) }
        }
    }
}

struct AddDeviceSheet: View {
    let store: CloudStore
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var board

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title("ui-cloud-add", theme: theme)
            if let code = store.pairing {
                BackupText.paragraph("ui-cloud-pair-note", theme: theme)
                HStack(spacing: theme.spacing(4)) {
                    if let image = QRCode.image(for: code.text) {
                        let side = QRCode.side(image, fitting: CGFloat(theme.metrics.h40) * 3)
                        Image(image, scale: 1, label: Text(L("ui-cloud-qr")))
                            .interpolation(.none).resizable().frame(width: side, height: side)
                            .padding(theme.spacing(3)).background(Color.white)
                    }
                    VStack(alignment: .leading, spacing: theme.spacing(3)) {
                        field(code.number, "ui-cloud-number", size: theme.spacing(4))
                        field(code.key, "ui-cloud-key", size: CGFloat(theme.metrics.title))
                    }
                }
                SecondClock { now in
                    Text(L("ui-cloud-remaining", ["time": cloudRemaining(expiry: code.expires, at: UInt64(now.timeIntervalSince1970))]))
                        .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
                HStack {
                    Button { store.copyPairing(code, to: board) } label: {
                        Label(L("ui-cloud-copy"), icon: .copy)
                    }.buttonStyle(RokanButtonStyle(kind: .text))
                    Spacer()
                    Button(L("ui-done")) { store.close() }.keyboardShortcut(.defaultAction)
                }
                .task(id: code.expires) {
                    try? await Task.sleep(for: .seconds(max(0, code.deadline.timeIntervalSinceNow)))
                    if !Task.isCancelled { store.expirePairing(code) }
                }
            } else {
                if app.lock.password {
                    BackupText.paragraph("ui-cloud-pair-password", theme: theme)
                    TextInput("ui-lock-password", text: Bindable(store.password).value, identifier: "cloud-add-password", secure: true, focusOnAppear: true)
                } else if store.snapshot.working { Spinner() }
                BackupText.problem(store.snapshot.problem, action: store.snapshot.problemAction, identifier: "cloud-add-error")
                HStack {
                    Spacer()
                    Button(L("ui-cancel")) { store.close() }.keyboardShortcut(.cancelAction)
                    Button(L("ui-continue")) { store.addDevice() }
                        .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                        .disabled(store.snapshot.working || (app.lock.password && store.password.value.isEmpty))
                }
            }
        }
        .padding(theme.spacing(4)).frame(width: CGFloat(theme.metrics.h40) * 13).floating()
        .task { if !app.lock.password && store.pairing == nil { store.addDevice() } }
    }

    private func field(_ value: String, _ label: String, size: CGFloat) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(verbatim: value)
                .font(.system(size: size, weight: .semibold, design: .monospaced))
                .tracking(size * 0.06)
                .fixedSize()
                .foregroundStyle(theme.color(.textEmphasis))
            Text(L(label)).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        }
        .accessibilityElement(children: .ignore).accessibilityLabel(L(label))
    }
}
