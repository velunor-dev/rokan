// File browser for the focused SSH session. Keep opening on the stable outer view so only a mounted panel
// opens a browser and content changes do not restart it. Sync drafts by FilesPlace because different sessions
// can have identical snapshots. See FilesPanelModel for pending reveals. Preserve terminal focus on mount.
import RokanCore
import RokanKit
import SwiftUI

struct FilesPanel: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var model
    @Environment(WindowState.self) private var window
    @Environment(FilesStore.self) private var files
    @Environment(SessionsStore.self) private var sessions
    @Environment(TransfersStore.self) private var transfers
    @Environment(\.confirmer) private var confirmer
    @Environment(\.filePicker) private var picker
    @Environment(\.downloads) private var downloads
    @Environment(\.editorOpener) private var editor
    @Environment(DocumentsStore.self) private var documents
    @Environment(\.documentPresenter) private var presenter
    @Environment(\.pasteboard) private var pasteboard
    @State private var width: CGFloat = 0

    var body: some View {
        let actions = FileActions(
            store: files, model: window.files, status: window.filesStatus, confirmer: confirmer, transfers: transfers,
            picker: picker, downloads: downloads, settings: settings, editor: editor,
            documents: documents, presenter: presenter, app: model, pasteboard: pasteboard
        )
        let theme = settings.theme
        let forms = window.files
        VStack(alignment: .leading, spacing: 0) {
            if let error = window.filesStatus.error {
                ErrorText(text: error)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .rokanTooltip(error, when: .truncated)
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
                    .accessibilityIdentifier("files-status")
            }
            if window.files.filterShown(files.snapshot) {
                filter
                    .padding(.horizontal, theme.spacing(3))
                    .padding(.vertical, theme.spacing(1))
            }
            if window.files.naming != nil { FileNameBar() }
            content(FilesPanelModel.body(files.snapshot, session: files.session), actions: actions)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task(id: files.session) {
            guard let session = files.session, !Task.isCancelled else { return }
            await files.open(session: session)
        }
        .onChange(of: files.place, initial: true) { window.files.sync(store: files) }
        .onChange(of: files.session) { _, session in
            _ = window.filesStatus.start()
            window.files.leave(session: session, sessions: sessions)
        }
        .onChange(of: window.files.revealStep(store: files, sessions: sessions), initial: true) { _, step in
            guard let step, let work = window.files.reveal(step, store: files, status: window.filesStatus) else { return }
            Task { await work() }
        }
        .sheet(item: Binding { forms.form } set: { if $0 == nil { forms.cancelForm() } }) { FileFormSheet(form: $0) }
    }

    @ViewBuilder private func content(_ body: FilesBody, actions: FileActions) -> some View {
        let theme = settings.theme
        switch body {
        case .note(let text):
            Text(text)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textTertiary))
                .multilineTextAlignment(.center)
                .padding(theme.spacing(3))
                .accessibilityIdentifier("files-note")
        case .loading:
            Spinner()
                .frame(width: CGFloat(theme.metrics.icon), height: CGFloat(theme.metrics.icon))
                .accessibilityIdentifier("files-loading")
        case .failed(let error):
            VStack(spacing: theme.spacing(2)) {
                ErrorText(text: error)
                    .multilineTextAlignment(.center)
                    .accessibilityIdentifier("files-error")
                ActionButton("ui-retry", icon: .arrowClockwise, identifier: "files-retry", busy: false, error: nil) { retry() }
            }
            .padding(theme.spacing(3))
        case .rows(let note):
            VStack(alignment: .leading, spacing: 0) {
                if let note {
                    Text(note)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .padding(.horizontal, theme.spacing(3))
                        .accessibilityIdentifier("files-rows-note")
                }
                let record = ColumnRecord(table: "files", defs: files.snapshot.columns, settings: settings, status: window.filesStatus)
                FileTable(
                    store: files, record: record, columns: record.columns(), theme: theme, width: width, settings: settings,
                    window: window, model: model, actions: actions
                )
                .choosesColumns { ColumnChooser(identifier: "files-columns-panel", record: record, close: $0) }
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
                .overlay { empty.padding(.top, CGFloat(theme.metrics.h28)) }
            }
        }
    }

    @ViewBuilder private var empty: some View {
        if files.snapshot.status == .ready, files.snapshot.shown == 0, let session = files.session {
            if files.snapshot.total > 0 {
                NoMatches(title: L("ui-files-no-match"), page: "files") { files.setFilter(session: session, text: "") }
            } else {
                EmptyPage("ui-files-empty", identifier: "files-empty").allowsHitTesting(false)
            }
        }
    }

    private var filter: some View {
        let files = files
        let status = window.filesStatus
        let state = files.snapshot.status
        return CommandField(
            text: files.snapshot.filter, placeholder: L("ui-files-filter"), identifier: "files-filter",
            focusOnAppear: window.files.filterFocusOnAppear, locked: state != .ready && state != .offline
        ) { text in
            guard let session = files.session else { return }
            _ = status.start()
            files.setFilter(session: session, text: text)
        }
        .onAppear { window.files.filterAppeared() }
    }

    private func retry() {
        guard let session = files.session else { return }
        _ = window.filesStatus.start()
        Task { await files.refresh(session: session) }
    }
}
