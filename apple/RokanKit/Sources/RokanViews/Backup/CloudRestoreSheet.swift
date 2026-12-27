// Decode a QR image locally. Never open its payload as a URL. Submit the code only after
// confirmation. Rust validates the scan ticket before the window updates its input.
import ImageIO
import RokanCore
import RokanKit
import SwiftUI
import UniformTypeIdentifiers
import Vision

struct CloudRestoreButton: View {
    @Environment(AppModel.self) private var app

    static func open(_ app: AppModel) {
        let cloud = app.cloud
        if cloud.snapshot.restoreAction == .login { cloud.open(.login, restore: true) }
        else { cloud.open(.restore) }
    }

    var body: some View {
        Button { Self.open(app) } label: { Label(L("ui-cloud-restore-open"), icon: .globe) }
            .disabled(!app.cloud.snapshot.canOpenSheet)
            .accessibilityIdentifier("cloud-restore-open")
    }
}

struct RestorePreviewSheet: View {
    let flow: RestoreFlow
    let preview: RestorePreview
    let created: String
    let sameRoot: Bool
    let replacesData: Bool
    let review: () -> Void
    @Environment(AppModel.self) private var model
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let plan = restorePlan(sameRoot: sameRoot, replacesData: replacesData, rootMissing: flow.snapshot.rootMissing, password: model.lock.password)
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title("ui-cloud-restore", theme: theme)
            let size = fileBytes(n: preview.size)
            Text(verbatim: [preview.device, created, size].joined(separator: " · "))
                .foregroundStyle(theme.color(.textSecondary))
            Grid(alignment: .leading, horizontalSpacing: theme.spacing(4), verticalSpacing: theme.spacing(2)) {
                GridRow {
                    Color.clear.frame(height: 1)
                    Text(L("ui-cloud-in-backup")).gridColumnAlignment(.trailing)
                    if preview.current != nil { Text(L("ui-cloud-on-mac")).gridColumnAlignment(.trailing) }
                }
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                row("ui-cloud-hosts", .hosts, \.hosts)
                row("ui-cloud-keys", .keys, \.keys)
                row("ui-cloud-secrets", .secrets, \.secrets)
                row("ui-cloud-commands", .commands, \.commands)
                row("ui-nav-costs", .costs, \.costs)
            }
            .padding(theme.spacing(3))
            .background(theme.color(.panel), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel)))
            if plan.info == "ui-cloud-different" {
                CloudBanner(text: L(plan.info)) {}
            } else {
                BackupText.paragraph(plan.info, theme: theme)
            }
            RestoreNotice(plan: plan)
            HStack(spacing: theme.spacing(2)) {
                Spacer()
                Button(L("ui-cancel")) { flow.close() }
                    .buttonStyle(RokanButtonStyle(kind: .text)).keyboardShortcut(.cancelAction)
                    .accessibilityIdentifier("restore-cancel")
                ActionButton(!plan.review ? "ui-cloud-restart-confirm" : "ui-cloud-restart-more", icon: nil,
                             identifier: "restore-preview", busy: flow.snapshot.busy, error: nil) {
                    if !plan.review { flow.confirm() } else { review() }
                }
                .buttonStyle(RokanButtonStyle(kind: .primary))
            }
            .disabled(flow.snapshot.restoring)
        }
        .font(Font(theme.font(.body)))
        .padding(theme.spacing(4)).frame(width: CGFloat(theme.metrics.h40) * 13).floating()
        .interactiveDismissDisabled(flow.snapshot.restoring)
    }

    private func row(_ title: String, _ name: CountField, _ field: KeyPath<Counts, UInt32>) -> some View {
        GridRow {
            Text(L(title))
            Text(verbatim: String(preview.backup[keyPath: field])).numeric()
            if let current = preview.current {
                Text(verbatim: String(current[keyPath: field])).numeric()
                    .foregroundStyle(theme.color(preview.changed.contains(name) ? .statusWarn : .textTertiary))
            }
        }
    }
}

struct CloudRestoreSheet: View {
    let store: CloudStore
    let flow: RestoreFlow
    @Environment(SettingsStore.self) private var settings
    @Environment(\.filePicker) private var picker
    @State private var selected: String?
    @State private var useCode = false
    private var theme: Theme { settings.theme }
    private var rows: [CloudBackup] { store.snapshot.backups + store.snapshot.otherVaults }
    private var choice: CloudBackup? { rows.first { $0.id == selected } ?? rows.first }

    var body: some View {
        VStack(alignment: .leading, spacing: theme.spacing(4)) {
            BackupText.title("ui-cloud-restore", theme: theme)
            if store.snapshot.justSignedIn, let email = store.snapshot.signedIn {
                CloudBanner(text: L("ui-cloud-welcome", ["email": email]),
                            detail: store.snapshot.otherData ? L("ui-cloud-other-data") : nil, symbol: .check) {}
                    .onDisappear { store.hideWelcome() }
            }
            if let backup = flow.snapshot.cloudBackup {
                if flow.snapshot.step == .checking {
                    HStack {
                        Spinner()
                        Text(L("ui-cloud-downloading", ["size": backup.fileSize]))
                    }
                } else {
                    key
                    CloudErrorAction(action: flow.snapshot.problemAction)
                }
            } else if store.snapshot.signingOut {
                Spinner()
            } else if store.snapshot.restoreAction == .retrySignOut {
                BackupText.problem(store.snapshot.problem, action: store.snapshot.problemAction, identifier: "cloud-list-error")
            } else if store.snapshot.restoreAction == .login {
                BackupText.paragraph("ui-cloud-expired", theme: theme)
            } else {
                list
            }
            HStack(spacing: theme.spacing(2)) {
                if useCode && flow.snapshot.step == .words {
                    Button(L("ui-cloud-scan")) {
                        if let ticket = flow.beginScan() { Task { await readQR(ticket) } }
                    }
                        .buttonStyle(RokanButtonStyle(kind: .text)).disabled(flow.snapshot.busy)
                }
                Spacer()
                Button(L("ui-cancel")) {
                    if flow.snapshot.cloudBackup != nil { flow.close() } else { store.close() }
                }.keyboardShortcut(.cancelAction).disabled(store.snapshot.signingOut)
                if store.snapshot.restoreAction == .retrySignOut {
                    Button(L("ui-cloud-retry-signout")) { store.signOut() }
                        .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                        .disabled(store.snapshot.signingOut)
                } else if store.snapshot.restoreAction == .login {
                    Button(L("ui-cloud-sign-in-again")) { store.open(.login, restore: true) }
                        .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                } else if flow.snapshot.step != .checking {
                    Button(L("ui-continue")) { proceed() }
                        .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                        .disabled(flow.snapshot.busy || store.snapshot.working || (flow.snapshot.step == .words
                            ? (useCode ? flow.pairing : flow.words).value.isEmpty : choice == nil))
                }
            }
        }
        .padding(theme.spacing(4)).frame(width: CGFloat(theme.metrics.h40) * 13).floating()
        .interactiveDismissDisabled(store.snapshot.signingOut)
        .task { if store.snapshot.sheet == .restore { store.refresh() } }
    }

    @ViewBuilder private var list: some View {
        HStack {
            Text(L("ui-cloud-owner", ["email": store.snapshot.signedIn ?? ""]))
            Spacer()
            Button(L("ui-cloud-switch-account")) {
                selected = nil
                store.signOut()
            }
            .buttonStyle(RokanButtonStyle(kind: .text)).disabled(store.snapshot.working)
        }
        if store.snapshot.working { Spinner() }
        else if rows.isEmpty && store.snapshot.problem == nil { BackupText.paragraph("ui-cloud-empty", theme: theme) }
        if !rows.isEmpty {
            let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radiusPanel))
            ScrollView {
                VStack(spacing: 1) {
                    ForEach(rows, id: \.id) { row in
                        let on = choice?.id == row.id
                        Button {
                            selected = row.id
                        } label: {
                            HStack(spacing: theme.spacing(3)) {
                                Image(icon: on ? .radioButtonFill : .circle).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                                CloudBackupLabel(backup: row)
                            }
                            .padding(.horizontal, theme.spacing(3)).frame(height: CGFloat(theme.metrics.h56))
                            .background(theme.color(on ? .selectionRow : .panel)).contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(store.snapshot.signingOut)
                        .accessibilityAddTraits(on ? .isSelected : [])
                    }
                }
            }
            .frame(height: CGFloat(theme.metrics.h56) * CGFloat(min(5, rows.count)) + CGFloat(min(4, rows.count - 1)))
            .background(theme.color(.separator)).clipShape(shape).overlay(shape.strokeBorder(theme.color(.separator)))
        }
        BackupText.problem(store.snapshot.problem, action: store.snapshot.problemAction, identifier: "cloud-list-error")
    }

    @ViewBuilder private var key: some View {
        BackupText.paragraph("ui-cloud-no-key", theme: theme)
        Picker(L("ui-cloud-restore"), selection: $useCode) {
            Text(L("ui-cloud-enter-words")).tag(false)
            Text(L("ui-cloud-use-code")).tag(true)
        }
        .labelsHidden().pickerStyle(.segmented).disabled(flow.snapshot.busy)
        .onChange(of: useCode) { flow.resetInput() }
        if useCode {
            TextInput("ui-cloud-code", text: Binding(get: { flow.pairing.value }, set: flow.editPairing),
                      identifier: "cloud-pair-code", secure: true, error: flow.snapshot.problem, focusOnAppear: true)
                .disabled(flow.snapshot.busy)
            Text(L("ui-cloud-code-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
        } else {
            RecoveryWordsField(words: flow.words, identifier: "restore-words", flow: flow, error: flow.snapshot.problem)
        }
    }

    private func proceed() {
        if flow.snapshot.step == .words {
            if useCode { flow.claim() } else { flow.submit() }
        } else if let choice {
            guard store.snapshot.sheet == .restore, !store.snapshot.working, store.snapshot.restoreAction == .choose else { return }
            store.close()
            flow.startCloud(choice)
        }
    }

    nonisolated static func scan(_ image: CGImage) -> String? {
        let request = VNDetectBarcodesRequest()
        request.symbologies = [.qr]
        try? VNImageRequestHandler(cgImage: image).perform([request])
        return request.results?.first?.payloadStringValue
    }

    private func readQR(_ ticket: UInt64) async {
        guard let path = await picker.pick(directory: false, types: [.image]) else { return }
        let code = await Task.detached { () -> String? in
            let options = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 2048] as CFDictionary
            guard let src = CGImageSourceCreateWithURL(URL(filePath: path) as CFURL, nil),
                  let image = CGImageSourceCreateThumbnailAtIndex(src, 0, options) else { return nil }
            return Self.scan(image)
        }.value
        if useCode { flow.finishScan(code, ticket: ticket) }
    }
}
