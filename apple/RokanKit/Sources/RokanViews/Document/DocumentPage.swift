// The content of a document window. While the app is locked nothing of the document is in it, neither its text nor its name.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct DocumentPage: View {
    let model: DocumentModel
    let app: AppModel
    let unlock: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.confirmer) private var confirmer
    @State private var problem: String?

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            header.zIndex(1)
            if app.lock.locked {
                notice(icon: .lock) {
                    Text(L("ui-lock-title")).accessibilityIdentifier("document-locked")
                } actions: {
                    Button(L("ui-lock-unlock"), action: unlock).accessibilityIdentifier("document-unlock")
                }
            } else {
                VStack(spacing: 0) {
                    content
                    DocumentStatusBar(model: model)
                }
                .dropdownHost()
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.text))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(theme.color(.background))
    }

    private var header: some View {
        let theme = settings.theme
        let state = model.state
        return HStack(spacing: theme.spacing(1)) {
            Text(verbatim: app.lock.locked ? "Rokan" : state.name)
                .fontWeight(.semibold).foregroundStyle(theme.color(.textEmphasis))
                .layoutPriority(1)
                .accessibilityAddTraits(.isHeader).accessibilityIdentifier("document-name")
            if !app.lock.locked {
                if state.dirty {
                    Circle().fill(theme.color(.textSecondary)).frame(width: theme.spacing(1), height: theme.spacing(1))
                        .accessibilityElement().accessibilityLabel(L("document-unsaved")).accessibilityIdentifier("document-unsaved")
                }
                let place = [state.host, state.dir].filter { !$0.isEmpty }.joined(separator: " · ")
                Text(verbatim: place)
                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                    .truncationMode(.middle).rokanTooltip(place, when: .truncated)
                    .accessibilityIdentifier("document-place")
            }
            Spacer(minLength: theme.spacing(1))
            if !app.lock.locked, state.status != .binary {
                IconButton(
                    symbol: .magnifyingGlass, label: L("document-find"), action: { model.find.open(replacing: false) },
                    identifier: "document-find"
                )
                if state.editable {
                    ActionButton("ui-save", icon: nil, identifier: "document-save", busy: state.saving, error: nil) {
                        Task { await model.save() }
                    }
                    .buttonStyle(RokanButtonStyle(kind: state.dirty ? .primary : .secondary, size: .compact))
                }
            }
        }
        .lineLimit(1)
        .padding(.leading, window.leadingInset).padding(.trailing, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
        .background(theme.color(.toolbar))
        .hairlineBelow()
    }

    @ViewBuilder private var content: some View {
        let theme = settings.theme
        switch model.state.status {
        case .binary:
            notice {
                Text(L("document-binary")).foregroundStyle(theme.color(.textEmphasis)).accessibilityIdentifier("document-binary")
                Text(verbatim: model.state.sizeText).foregroundStyle(theme.color(.textSecondary))
                if let problem { ErrorText(text: problem).accessibilityIdentifier("document-problem") }
            } actions: {
                Button(L("ui-files-action-open-external")) { Task { problem = await model.source.openExternal() } }
                    .accessibilityIdentifier("document-open-external")
                Button(L("ui-files-download")) { Task { problem = await model.source.download() } }.accessibilityIdentifier("document-download")
            }
        case .failed(let message):
            notice {
                ErrorText(text: message).accessibilityIdentifier("document-failed")
            } actions: {
                Button(L("ui-retry")) { reload() }.accessibilityIdentifier("document-retry")
            }
        case .loading, .ready:
            bar
            DocumentTextArea(
                model: model,
                style: .init(
                    theme: theme, family: settings.snapshot.terminalFont,
                    size: CGFloat(settings.snapshot.terminalFontSize) * CGFloat(theme.metrics.scale)
                ),
                label: model.state.name
            )
            .overlay(alignment: .topTrailing) {
                if model.find.isOpen { FindPanel(model: model).padding(.top, theme.spacing(1)).padding(.trailing, theme.spacing(2)) }
            }
        }
    }

    @ViewBuilder private var bar: some View {
        if let message = model.parts.problem {
            DocumentBar(message: message, alert: true) {
                Button(L("ui-retry")) { model.parts.resume() }.accessibilityIdentifier("document-retry")
            }
        } else {
            switch model.state.problem {
            case .changed(let message):
                DocumentBar(message: message) {
                    Button(L("document-reload")) { reload() }.accessibilityIdentifier("document-reload")
                    Button(L("ui-transfers-conflict-skip")) { model.dismissProblem() }.accessibilityIdentifier("document-skip")
                    Button(L("ui-transfers-conflict-overwrite")) { Task { await model.save(overwrite: true) } }
                        .accessibilityIdentifier("document-overwrite")
                }
            case .failed(let message):
                DocumentBar(message: message, alert: true) {
                    Button(L("ui-retry")) { Task { await model.save() } }.accessibilityIdentifier("document-retry")
                }
            case nil:
                if let message = model.state.readOnly { DocumentBar(message: message) {} }
            }
        }
    }

    private func reload() {
        Task { await model.reload(asking: confirmer) }
    }

    private func notice(
        icon: Icon? = nil, @ViewBuilder text: () -> some View, @ViewBuilder actions: () -> some View
    ) -> some View {
        let theme = settings.theme
        return VStack(spacing: theme.spacing(2)) {
            if let icon { Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true) }
            text().multilineTextAlignment(.center)
            HStack(spacing: theme.spacing(1), content: actions).buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
        }
        .foregroundStyle(theme.color(.textSecondary))
        .padding(theme.spacing(4))
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(theme.color(.terminal))
    }
}

private struct DocumentBar<Actions: View>: View {
    let message: String
    var alert = false
    @ViewBuilder let actions: () -> Actions
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(1)) {
            Image(icon: .warning).glyph(CGFloat(theme.metrics.iconSmall))
                .foregroundStyle(theme.color(alert ? .statusAlert : .statusWarn)).accessibilityHidden(true)
            Text(message).fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("document-problem")
            Spacer(minLength: theme.spacing(1))
            actions().buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact)).fixedSize()
        }
        .padding(.leading, theme.spacing(2)).padding(.trailing, theme.spacing(1)).padding(.vertical, theme.spacing(0))
        .frame(minHeight: CGFloat(theme.metrics.h40))
        .background(theme.color(.panel))
        .hairlineBelow()
        .onChange(of: message, initial: true) { AccessibilityNotification.Announcement(message).post() }
    }
}

private struct DocumentStatusBar: View {
    @Bindable var model: DocumentModel
    @Environment(SettingsStore.self) private var settings
    @Environment(\.confirmer) private var confirmer

    var body: some View {
        let theme = settings.theme
        let state = model.state
        let shown = state.status == .ready || state.status == .loading
        let goingTo = model.goingTo
        HStack(spacing: theme.spacing(3)) {
            if state.status == .loading {
                Text(state.loadingText).accessibilityIdentifier("document-loading")
            } else if state.status == .ready {
                Button { model.goingTo.toggle() } label: { Text(model.place).contentShape(Rectangle()) }
                    .buttonStyle(.plain)
                    .rokanTooltip(L("document-goto"))
                    .accessibilityLabel(L("document-goto")).accessibilityValue(model.place).accessibilityIdentifier("document-position")
                    .rokanPopover(isPresented: Binding { goingTo } set: { if !$0 { model.endGoingTo() } }, hasField: true) { GoToField(model: model) }
                if state.partial { Text(L("ai-tier-read-only")).accessibilityIdentifier("document-read-only") }
                if !state.savingText.isEmpty { Text(state.savingText).accessibilityIdentifier("document-saving") }
            }
            Spacer(minLength: 0)
            if shown {
                Button(L("document-wrap")) { model.wraps.toggle() }
                    .buttonStyle(RokanButtonStyle(kind: model.wraps ? .secondary : .text, size: .compact, on: model.wraps))
                    .accessibilityAddTraits(model.wraps ? .isSelected : []).accessibilityIdentifier("document-wrap")
                if !state.encoding.isEmpty {
                    MenuButton(
                        labelID: "ui-editor-encoding", value: state.encoding, identifier: "document-encoding",
                        choices: state.encodings.map { Choice(value: $0, title: $0, identifier: "document-encoding-\($0)") },
                        selected: state.encoding, canOpen: { !model.state.saving }
                    ) { encoding in
                        Task { await model.reload(encoding: encoding, asking: confirmer) }
                    } label: { _ in
                        Text(verbatim: state.encoding).contentShape(Rectangle())
                    }
                }
                Text(verbatim: state.lineEnding).accessibilityIdentifier("document-line-ending")
                Text(verbatim: state.language).accessibilityIdentifier("document-language")
            }
        }
        .font(Font(theme.font(.small))).numeric()
        .foregroundStyle(theme.color(.textSecondary))
        .lineLimit(1)
        .padding(.horizontal, theme.spacing(2))
        .frame(height: CGFloat(theme.metrics.h24))
        .background(theme.color(.panel))
        .overlay(alignment: .top) { theme.color(.separator).frame(height: CGFloat(theme.metrics.separator)) }
    }
}

private struct GoToField: View {
    @Bindable var model: DocumentModel
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            CommandField(
                text: model.target, placeholder: L("document-goto-placeholder"), identifier: "document-goto", focusOnAppear: true, small: true,
                invalid: model.targetProblem != nil
            ) {
                model.target = $0
            } command: { selector in
                switch selector {
                case #selector(NSResponder.insertNewline(_:)): Task { await model.go() }
                case #selector(NSResponder.cancelOperation(_:)): model.endGoingTo()
                default: return false
                }
                return true
            }
            if let problem = model.targetProblem {
                ErrorText(text: problem, role: .small).fixedSize(horizontal: false, vertical: true).accessibilityIdentifier("document-goto-problem")
            }
        }
        .padding(theme.spacing(1))
        .frame(width: CGFloat(theme.metrics.detailWidth) * 0.75)
    }
}
