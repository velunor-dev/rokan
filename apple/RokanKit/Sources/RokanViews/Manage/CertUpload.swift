// Use the injected picker for both PEM inputs. Only the pending replacement
// confirmation can retry a submission, and only while its sheet is present.
import RokanCore
import RokanKit
import SwiftUI

struct CertUpload: View {
    @Bindable var draft: CertificateDraft
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.filePicker) private var picker
    private var theme: Theme { settings.theme }

    var body: some View {
        let title = draft.replacing.map { L("manage-cert-replace") + " · " + certPrimaryName(cert: $0) } ?? L("manage-cert-upload")
        FormDialog(title: title, close: close, width: .compact) {
            if draft.replacing?.usageIncomplete == true { Text(L("manage-cert-incomplete")).foregroundStyle(theme.color(.textAlert)) }
            if let cert = draft.replacing, !cert.usedBy.isEmpty {
                Label(L("ui-cert-replace-note", ["count": String(cert.usedBy.count), "sites": cert.usedBy.joined(separator: L("list-separator"))]),
                      icon: .warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            input(privateKey: false)
            input(privateKey: true)
            if let output = draft.output { SiteOutput(text: output) }
        } actions: {
            Button(L("ui-cancel"), action: close).buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L(draft.replacing == nil ? "ui-transfers-upload" : "ui-shortcut-replace")) {
                store.submit(draft)
            }.buttonStyle(RokanButtonStyle(kind: .primary))
                .disabled(store.refused(.certificate(id: draft.replacing?.rokanID)) || draft.chain.isEmpty || draft.key.value.isEmpty || draft.chain.utf8.count > Int(uploadLimit()) || draft.key.value.utf8.count > Int(uploadLimit()))
        }
        .disabled(draft.submitting).interactiveDismissDisabled(draft.submitting)
        .onDisappear { draft.clear() }
        .sheet(isPresented: Binding(get: { !draft.uncovered.isEmpty }, set: { if !$0 { draft.clear() } })) {
            let domains = draft.uncovered.joined(separator: L("list-separator"))
            let sites = draft.replacing?.usedBy.joined(separator: L("list-separator")) ?? ""
            ConfirmDialog(title: L("ui-cert-uncovered"),
                          description: sites.isEmpty ? L("manage-cert-uncovered", ["domains": domains])
                              : L("ui-cert-uncovered-note", ["domains": domains, "sites": sites]),
                          action: L("ui-cert-replace-anyway"), danger: true, identifier: "cert-replace",
                          cancel: draft.clear, confirm: { store.submit(draft, confirm: true) })
        }
    }

    private func close() {
        draft.clear()
        store.upload = nil
    }

    private func input(privateKey: Bool) -> some View {
        let key = privateKey ? "ui-cert-private" : "ui-cert-chain"
        @Bindable var secret = draft.key
        let oversized = (privateKey ? secret.value : draft.chain).utf8.count > Int(uploadLimit())
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(L(key)).font(Font(theme.font(.small)))
            SiteText(label: L(key), text: privateKey ? $secret.value : $draft.chain,
                     height: CGFloat(theme.metrics.h32) * (privateKey ? 2 : 3.25),
                     placeholder: L(privateKey ? "ui-cert-private-hint" : "ui-cert-chain-hint"), compact: true)
                .privacySensitive(privateKey)
                .accessibilityValue(privateKey ? "" : draft.chain)
            Button {
                Task {
                    if let path = await picker.pick(directory: false, types: [], showHidden: false), store.upload === draft {
                        draft.read(path, privateKey: privateKey)
                    }
                }
            } label: { Label(L("ui-key-file"), icon: .folder) }.buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).accessibilityLabel(L(key) + " · " + L("ui-key-file"))
            if let message = oversized ? L("manage-cert-too-large") : draft.keyError == privateKey ? draft.message : nil {
                ErrorText(text: message).fixedSize(horizontal: false, vertical: true)
            }
            Text(L(privateKey ? "ui-cert-private-note" : "ui-cert-chain-note"))
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary)).fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct DeleteCertificate: View {
    let cert: CertItem
    @Environment(ManageStore.self) private var store
    var body: some View {
        if cert.usedBy.isEmpty && !cert.usageIncomplete {
            ConfirmDialog(title: L("ui-cert-delete-title", ["name": certPrimaryName(cert: cert)]), description: L("ui-cert-delete-detail"),
                          action: L("manage-cert-delete"), danger: true, identifier: "cert-delete",
                          cancel: { store.deletingCert = nil }, confirm: { Task { await store.deleteCertificate(cert) } })
        } else {
            FormDialog(title: L("manage-cert-delete-blocked"), close: { store.deletingCert = nil }, width: .compact) {
                if cert.usageIncomplete { Text(L("manage-cert-incomplete")) }
                if !cert.usedBy.isEmpty {
                    Text(L("manage-cert-in-use", ["sites": cert.usedBy.joined(separator: L("list-separator"))])).fixedSize(horizontal: false, vertical: true)
                }
            } actions: {
                Button(L("ui-close")) { store.deletingCert = nil }.buttonStyle(RokanButtonStyle(kind: .primary))
            }
        }
    }
}
