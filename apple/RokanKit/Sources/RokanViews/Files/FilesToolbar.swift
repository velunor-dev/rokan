// File browser dock accessory. Keep overflow actions consistent with the visible controls and use FileActions
// for selection checks. Capture the session and path draft at the event before scheduling navigation so a focus
// change cannot redirect it.
//
// Windows paths are shown as Windows writes them and stay as the core has them everywhere else. The drives are listed at
// /, which the folder in front leads to.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct FilesToolbar: View {
    @Environment(SettingsStore.self) private var settings
    @Environment(AppModel.self) private var app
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

    private static let rowActions: [(action: FileAction, identifier: String, labelID: String)] = [
        (.copyPath, "files-copy-path", "ui-files-copy-path"), (.move, "files-move", "ui-files-move"),
        (.permissions, "files-permissions", "ui-files-permissions"),
    ]

    private enum Action: CaseIterable {
        case upload, download, newFolder, refresh
    }

    var body: some View {
        let theme = settings.theme
        let spacing = theme.spacing(1)
        Rows(gap: spacing) {
            up
            path.frame(
                minWidth: CGFloat(theme.metrics.h28) * 2, idealWidth: CGFloat(theme.metrics.sidebarWidth), maxWidth: .infinity
            )
            .onAppear { window.files.pathVisible = true }
            .onDisappear { window.files.pathVisible = false }
            ViewThatFits(in: .horizontal) {
                HStack(spacing: spacing) {
                    follow(titled: true)
                    ForEach(Action.allCases, id: \.self) { button($0) }
                    more(overflow: [])
                }
                HStack(spacing: spacing) {
                    follow(titled: true)
                    more(overflow: Action.allCases)
                }
                HStack(spacing: spacing) {
                    follow(titled: false)
                    more(overflow: Action.allCases)
                }
            }
        }
    }

    private var actions: FileActions {
        FileActions(
            store: files, model: window.files, status: window.filesStatus, confirmer: confirmer, transfers: transfers,
            picker: picker, downloads: downloads, settings: settings, editor: editor,
            documents: documents, presenter: presenter, app: app, pasteboard: pasteboard
        )
    }

    private func icon(
        _ icon: Icon, _ labelID: String, _ identifier: String, enabled: Bool = true, help: String? = nil,
        action: @escaping @MainActor () -> Void
    ) -> some View {
        IconButton(icon: icon, color: .textSecondary, animateIcon: icon == .arrowClockwise, labelID: labelID, identifier: identifier, action: action)
            .disabled(!enabled)
            .rokanTooltip(help ?? L(labelID))
    }

    private var up: some View {
        let model = window.files
        let status = window.filesStatus
        let files = files
        return icon(.arrowUp, "ui-files-up", "files-up", enabled: FilesPanelModel.canUp(files.snapshot)) {
            if let up = model.up(store: files, status: status) { Task { await up() } }
        }
    }

    @ViewBuilder private var path: some View {
        let theme = settings.theme
        if window.files.pathDraft != nil {
            HStack(spacing: theme.spacing(1)) {
                if leaving { folder }
                pathInput
            }
        } else {
            let parts = Self.levels(files.snapshot.path)
            let windows = files.snapshot.windows
            HStack(spacing: 0) {
                ViewThatFits(in: .horizontal) {
                    levels(parts, compact: false, windows: windows).fixedSize()
                    levels(parts, compact: true, windows: windows)
                }
                .layoutPriority(1)
                Button { _ = window.focusFilesPath(files) } label: {
                    Color.clear.frame(minWidth: theme.spacing(2)).contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L("ui-files-path"))
                .accessibilityIdentifier("files-edit-path")
            }
            .font(Font(theme.font(.body)))
            .foregroundStyle(theme.color(.textSecondary))
            .frame(height: CGFloat(theme.metrics.h28))
            .disabled(!FilesPanelModel.canGo(files.snapshot, session: files.session))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("files-breadcrumbs")
        }
    }

    private var leaving: Bool { files.snapshot.opening.map { $0.row == nil } ?? false }

    @ViewBuilder private var folder: some View {
        let side = CGFloat(settings.theme.metrics.iconSmall)
        if leaving {
            Spinner().frame(width: side, height: side)
        } else {
            Image(icon: .folder).glyph(side)
        }
    }

    static func levels(_ path: String) -> [String] {
        var levels = ["/"]
        var current = ""
        for part in path.split(separator: "/") {
            current += "/" + part
            levels.append(current)
        }
        return levels
    }

    static func shown(_ path: String, windows: Bool) -> String {
        windows ? windowsPathText(path: path) : path
    }

    static func ancestors(_ parts: [String]) -> ArraySlice<String> {
        parts.dropFirst().dropLast(2)
    }

    private func levels(_ parts: [String], compact: Bool, windows: Bool) -> some View {
        let theme = settings.theme
        let hidden = compact ? Self.ancestors(parts) : []
        let hit = CGFloat(theme.metrics.h24)
        return HStack(spacing: theme.spacing(0)) {
            Button { go("/") } label: {
                HStack(spacing: theme.spacing(1)) {
                    folder
                    if !windows { Text("/") }
                }
                .frame(height: hit).contentShape(Rectangle())
            }
                .buttonStyle(.plain)
                .fixedSize()
                .accessibilityLabel(L("ui-files-root"))
                .accessibilityValue(leaving ? L("ui-in-progress") : "")
                .accessibilityIdentifier("files-level-/")
            if !hidden.isEmpty {
                RokanMenu {
                    for level in hidden {
                        MenuEntry(title: Self.shown(level, windows: windows), icon: .folder) { go(level) }
                    }
                } label: {
                    Text("…").frame(width: hit, height: hit).contentShape(Rectangle())
                }
                .fixedSize()
                .accessibilityLabel(L("ui-files-ancestors"))
                .accessibilityIdentifier("files-ancestors")
            }
            ForEach(parts.dropFirst(1 + hidden.count), id: \.self) { level in
                Image(icon: .caretRight).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityHidden(true)
                Button { go(level) } label: {
                    Text(verbatim: level.split(separator: "/").last.map(String.init) ?? "/")
                        .fontWeight(level == parts.last ? .semibold : .regular)
                        .lineLimit(1).truncationMode(.middle)
                        .padding(.horizontal, theme.spacing(0))
                        .frame(height: CGFloat(theme.metrics.h24))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .foregroundStyle(theme.color(level == parts.last ? .textEmphasis : .textSecondary))
                .rokanTooltip(Self.shown(level, windows: windows))
                .accessibilityIdentifier("files-level-" + level)
            }
        }
    }

    private func go(_ path: String) {
        guard let session = files.session else { return }
        window.filesStatus.run { try await files.go(session: session, path: path).get() }
    }

    private var pathInput: some View {
        let model = window.files
        let status = window.filesStatus
        let files = files
        return CommandField(
            text: model.pathDraft ?? Self.shown(files.snapshot.path, windows: files.snapshot.windows), placeholder: L("ui-files-path"), identifier: "files-path",
            request: model.pathRequests, focusOnAppear: true, locked: !FilesPanelModel.canGo(files.snapshot, session: files.session), mono: true, small: true
        ) {
            model.editPath($0, store: files)
        } command: { selector in
            switch selector {
            case #selector(NSResponder.insertNewline(_:)):
                if let commit = model.commitPath(store: files, status: status) { Task { await commit() } }
                return true
            case #selector(NSResponder.cancelOperation(_:)):
                guard model.pathDraft != nil else { return false }
                model.cancelPath()
                return true
            default: return false
            }
        }
    }

    private func follow(titled: Bool) -> some View {
        let model = window.files
        let status = window.filesStatus
        let files = files
        let silent = files.session != nil && files.snapshot.status != .offline && sessions.focusedSession?.cwd == nil
        let on = status.value(files.snapshot.follow) && !silent
        let hint = L(silent ? "ui-files-follow-unreported" : titled ? "ui-tip-files-follow" : "ui-files-follow")
        let turn = { _ = model.toggleFollow(silent: silent, store: files, status: status, confirmer: confirmer) }
        return HStack(spacing: settings.theme.spacing(0)) {
            if titled {
                Text(L("ui-files-follow"))
                    .font(Font(settings.theme.font(.body)))
                    .foregroundStyle(settings.theme.color(.textSecondary))
                    .lineLimit(1)
                    .onTapGesture(perform: turn)
                    .accessibilityHidden(true)
            }
            Toggle(L("ui-files-follow"), isOn: Binding(get: { on }, set: { _ in turn() }))
                .toggleStyle(RokanToggle())
                .accessibilityIdentifier("files-follow")
        }
        .fixedSize()
        .rokanTooltip(hint)
    }

    private func spec(_ action: Action) -> (icon: Icon, labelID: String, identifier: String, enabled: Bool) {
        switch action {
        case .upload: (.trayArrowUp, "ui-files-upload", "files-upload", files.snapshot.actionable)
        case .download:
            (.trayArrowDown, "ui-files-download", "files-download", FilesPanelModel.canDownload(files.snapshot, rows: files.selectedRows))
        case .newFolder: (.folderPlus, "ui-files-new-folder", "files-new-folder", files.snapshot.actionable)
        case .refresh: (.arrowClockwise, "ui-files-refresh", "files-refresh", FilesPanelModel.canRefresh(files.snapshot))
        }
    }

    private func button(_ action: Action) -> some View {
        let spec = spec(action)
        let unselected = action == .download && !spec.enabled && files.snapshot.actionable
        return icon(spec.icon, spec.labelID, spec.identifier, enabled: spec.enabled, help: unselected ? L("ui-files-download-none") : nil) {
            run(action)
        }
    }

    private func run(_ action: Action) {
        let model = window.files
        let status = window.filesStatus
        let files = files
        switch action {
        case .upload: actions.beginUpload()
        case .download: actions.beginDownload()
        case .newFolder: actions.beginFolder()
        case .refresh: if let refresh = model.refresh(store: files, status: status) { Task { await refresh() } }
        }
    }

    private func more(overflow: [Action]) -> some View {
        let theme = settings.theme
        let model = window.files
        let status = window.filesStatus
        let files = files
        let actions = actions
        return RokanMenu {
            for action in overflow {
                let spec = spec(action)
                MenuEntry(title: L(spec.labelID), icon: spec.icon, enabled: spec.enabled, identifier: spec.identifier) { run(action) }
            }
            for row in Self.rowActions {
                MenuEntry(
                    title: L(row.labelID), icon: fileActionIcon(action: row.action), enabled: actions.canRun(row.action), identifier: row.identifier
                ) { actions.beginRows(row.action) }
            }
            MenuEntry(title: L("ui-files-filter"), icon: .funnelSimple, identifier: "files-show-filter") {
                model.toggleFilter(store: files, status: status)
            }
            let hidden = files.snapshot.showHidden
            MenuEntry.choice(title: L("ui-files-show-hidden"), checked: hidden, identifier: "files-show-hidden") {
                Task { await model.setShowHidden(!hidden, store: files, status: status) }
            }
        } label: {
            Image(icon: .dotsThree).glyph(CGFloat(theme.metrics.iconSmall))
                .foregroundStyle(theme.color(.textSecondary))
                .frame(width: CGFloat(theme.metrics.h24), height: CGFloat(theme.metrics.h24))
        }
        .accessibilityLabel(L("ui-more"))
        .accessibilityIdentifier("files-more")
        .rokanTooltip(L("ui-more"))
    }
}

private struct Rows: Layout {
    let gap: CGFloat

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let ideal = subviews.reduce(gap * CGFloat(subviews.count - 1)) { $0 + $1.sizeThatFits(.unspecified).width }
        let width = proposal.width ?? ideal
        let first = subviews.prefix(2).map { $0.sizeThatFits(.unspecified).height }.max() ?? 0
        guard ideal > width else { return CGSize(width: width, height: max(first, subviews[2].sizeThatFits(.unspecified).height)) }
        return CGSize(width: width, height: first + gap + subviews[2].sizeThatFits(ProposedViewSize(width: width, height: nil)).height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let (up, path, actions) = (subviews[0], subviews[1], subviews[2])
        let ideal = subviews.reduce(gap * CGFloat(subviews.count - 1)) { $0 + $1.sizeThatFits(.unspecified).width }
        let lead = up.sizeThatFits(.unspecified).width + gap
        let wraps = ideal > bounds.width
        let first = wraps ? max(up.sizeThatFits(.unspecified).height, path.sizeThatFits(.unspecified).height) : bounds.height
        let middle = bounds.minY + first / 2
        let tail = wraps ? 0 : actions.sizeThatFits(.unspecified).width + gap
        up.place(at: CGPoint(x: bounds.minX, y: middle), anchor: .leading, proposal: .unspecified)
        path.place(
            at: CGPoint(x: bounds.minX + lead, y: middle), anchor: .leading,
            proposal: ProposedViewSize(width: bounds.width - lead - tail, height: nil)
        )
        guard wraps else {
            return actions.place(at: CGPoint(x: bounds.maxX, y: middle), anchor: .trailing, proposal: .unspecified)
        }
        actions.place(
            at: CGPoint(x: bounds.minX, y: bounds.minY + first + gap), anchor: .topLeading,
            proposal: ProposedViewSize(width: bounds.width, height: nil)
        )
    }
}
