// Connection editor sheet and fields shared by both modes. Keep the footer outside the scrolling body.
// macOS centers a sheet again when its fitting size changes. Hold the transparent sheet
// steady and resize the clipped panel inside it. Both scroll views keep their own target layout.
// On macOS 27 a clear presentation background leaves the sheet's own backing in place, larger than the panel. AppKit adds
// that backing as the sheet comes on screen, so ClearSheet hides it then, and puts it back for the next form in the same
// window. AppKit also outlines what the panel's own shadow leaves of the sheet, and dims all of the sheet under another
// one. ClearSheet turns both off, and the panel dims itself.
// Yield before moving keyboard focus so field commits do not block the first resize layout.
// Use EditorModel's error anchors and reveal serial so repeated failures on the same field scroll and announce
// again. A connection test must leave save and cancel available.
// The footer of the simple form has no room for the way to add a Windows computer beside its buttons, so it stands above,
// its icon in line with them. A frame with only a least height shrinks to the height it is offered, so the footer takes its
// own height to be measured.
import AppKit
import RokanCore
import RokanKit
import SwiftUI

struct EditorSheet: View {
    let maxHeight: CGFloat
    let maxWidth: CGFloat
    @Environment(EditorStore.self) private var editor
    @Environment(HostsStore.self) private var hosts
    @Environment(KeysStore.self) private var keys
    @Environment(WindowState.self) private var window
    @Environment(AppModel.self) private var app
    @Environment(\.confirmer) private var confirmer

    var body: some View {
        EditorShell(
            model: EditorModel(editor: editor, hosts: hosts, keys: keys, window: window, app: app, confirmer: confirmer),
            maxHeight: maxHeight, maxWidth: maxWidth
        )
        .id(window.editorRevision)
        .forwardSheet(origin: .editor)
    }
}

private struct EditorShell: View {
    @ControlMotion private var motion
    @State private var model: EditorModel
    @State private var focusAdvanced: Bool
    @Environment(WindowState.self) private var window
    let maxHeight: CGFloat
    let maxWidth: CGFloat
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @State private var covered = false

    init(model: EditorModel, maxHeight: CGFloat, maxWidth: CGFloat) {
        _model = State(initialValue: model)
        _focusAdvanced = State(initialValue: model.advanced)
        self.maxHeight = maxHeight
        self.maxWidth = maxWidth
    }

    var body: some View {
        let theme = settings.theme
        let metrics = theme.metrics
        let line = CGFloat(metrics.separator) / displayScale
        let chrome = CGFloat(metrics.h56) + max(footerHeight, CGFloat(metrics.editorFooterHeight)) + 2 * line
        let simple = CGSize(width: min(CGFloat(metrics.editorSimpleWidth), maxWidth), height: min(contentHeight + chrome, maxHeight))
        let advanced = CGSize(width: min(CGFloat(metrics.editorAdvancedWidth), maxWidth), height: min(CGFloat(metrics.editorAdvancedHeight), maxHeight))
        let size = model.advanced ? advanced : simple
        let animation = motion.editorResize
        VStack(spacing: 0) {
            header
            separator(line)
            ZStack(alignment: .top) {
                page(advanced: false, size: simple, chrome: chrome, animation: animation) {
                    ScrollView {
                        EditorSimple(model: model, focus: !focusAdvanced)
                            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                            .overlayScrollers()
                    }
                }
                page(advanced: true, size: advanced, chrome: chrome, animation: animation) {
                    EditorAdvanced(model: model, focus: focusAdvanced)
                }
            }
            .frame(width: size.width, height: max(0, size.height - chrome), alignment: .top)
            .clipped()
            .disabled(model.busy)
            separator(line)
            footer
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
        }
        .frame(width: size.width, height: size.height, alignment: .top)
        .clipped()
        .trackingTransition(model.advanced)
        .animation(animation, value: model.advanced)
        .floating()
        .overlay { Scrim(shown: covered).clipShape(RoundedRectangle(cornerRadius: CGFloat(metrics.radiusDialog))) }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("sheet-editor")
        .dropdownHost()
        .frame(width: advanced.width, height: max(advanced.height, simple.height), alignment: .top)
        .presentationBackground(.clear)
        .background(ClearSheet(covered: $covered))
        .task(id: model.advanced) {
            guard focusAdvanced != model.advanced else { return }
            if animation != nil { await Task.yield() }
            if !Task.isCancelled { focusAdvanced = model.advanced }
        }
        .onAppear { window.activeEditor = model }
        .onChange(of: model.editor.snapshot.testRejection) { model.rejected() }
        .onDisappear { model.dismissed() }
    }

    private func page(
        advanced: Bool, size: CGSize, chrome: CGFloat, animation: Animation?, @ViewBuilder content: @escaping () -> some View
    ) -> some View {
        let active = model.advanced == advanced
        return ScrollViewReader { proxy in
            content()
                .task(id: model.revealed) {
                    guard active, let field = model.revealed?.field else { return }
                    proxy.scrollTo(EditorModel.anchor(field), anchor: .center)
                    if let message = model.fieldError(field) { AccessibilityNotification.Announcement(message).post() }
                }
        }
        .frame(width: size.width, height: max(0, size.height - chrome))
        .disabled(focusAdvanced != advanced)
        .allowsHitTesting(active)
        .accessibilityHidden(!active)
        .opacity(active ? 1 : 0)
        .animation(active ? nil : animation, value: active)
    }

    private func separator(_ height: CGFloat) -> some View {
        Rectangle().fill(settings.theme.color(.separator)).frame(height: height)
    }

    private var header: some View {
        let snapshot = model.editor.snapshot
        let modes = [
            Choice(value: false, title: L("ui-editor-mode-simple"), identifier: "editor-mode-simple"),
            Choice(value: true, title: L("ui-editor-mode-advanced"), identifier: "editor-mode-advanced"),
        ]
        return SheetHeader(
            title: L(snapshot.id == nil ? "ui-editor-title-new" : "ui-editor-title-edit"),
            subtitle: snapshot.id == nil ? nil : snapshot.name,
            closeIdentifier: "editor-close", canClose: !model.busy, close: { Task { await model.cancel() } }
        ) {
            if let error = model.modeStatus.error {
                ErrorText(text: error)
                    .lineLimit(1)
                    .rokanTooltip(error, when: .truncated)
                    .accessibilityIdentifier("editor-mode-error")
            }
            SegControl(labelID: "ui-editor-mode", choices: modes, selected: model.advanced) { on in
                model.setAdvanced(on)
            }
        }
    }

    private var footer: some View {
        let theme = settings.theme
        let layout = model.advanced
            ? AnyLayout(HStackLayout(spacing: theme.spacing(2))) : AnyLayout(VStackLayout(alignment: .leading, spacing: theme.spacing(1)))
        return layout {
            if model.editor.snapshot.id == nil {
                Button { Task { await model.addWindowsHost() } } label: { Label(L("win-setup-entry"), icon: .monitor) }
                    .buttonStyle(RokanButtonStyle(kind: .text))
                    .accessibilityIdentifier("editor-windows")
                    .padding(.leading, model.advanced ? 0 : -theme.spacing(2))
            }
            actions
        }
        .disabled(model.busy)
        .padding(.leading, theme.spacing(4))
        .padding(.trailing, theme.spacing(3))
        .padding(.vertical, theme.spacing(2))
        .frame(minHeight: CGFloat(theme.metrics.editorFooterHeight))
        .fixedSize(horizontal: false, vertical: true)
    }

    private var actions: some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            ActionButton(
                "ui-editor-test", icon: .check, identifier: "editor-test", busy: model.testing,
                error: model.testResult?.passed == false ? "" : nil, succeeded: Int(model.editor.snapshot.testPasses)
            ) { model.test() }
            .disabled(model.removing != nil)
            if let result = model.testResult { testResult(result).layoutPriority(-1) }
            Spacer(minLength: 0)
            Button(L("ui-cancel")) { Task { await model.cancel() } }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(.cancelAction)
                .rokanTooltip("\(L("ui-cancel"))  ⎋")
                .accessibilityIdentifier("editor-cancel")
            ActionButton("ui-save", icon: nil, identifier: "editor-save", busy: model.pending == .save, error: nil) {
                Task { await model.save() }
            }
            .keyboardShortcut("s", modifiers: .command)
            .rokanTooltip("\(L("ui-save"))  ⌘S")
            .disabled(model.removing != nil)
            ActionButton("ui-save-connect", icon: nil, identifier: "editor-save-connect", busy: model.pending == .connect, error: nil) {
                Task { await model.saveAndConnect() }
            }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .disabled(model.removing != nil)
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary))
    }

    private func testResult(_ result: (passed: Bool, summary: String, text: String)) -> some View {
        let theme = settings.theme
        let glyph = CGFloat(theme.metrics.iconSmall)
        return HStack(spacing: theme.spacing(1)) {
            Image(icon: result.passed ? .circleFill : .warning).glyph(result.passed ? glyph / 2 : glyph).accessibilityHidden(true)
                .foregroundStyle(theme.color(result.passed ? .statusOk : .statusAlert))
            if result.passed {
                Text(L("ui-editor-test-ok"))
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.statusOk))
                    .fixedSize()
            }
            Text(result.passed ? "· " + result.summary : result.summary)
                .font(Font(theme.font(.small)).monospaced())
                .foregroundStyle(theme.color(result.passed ? .textSecondary : .statusAlert))
                .lineLimit(1)
                .truncationMode(.middle)
        }
        .rokanTooltip(result.text)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(result.passed ? L("ui-editor-test-ok") : L("ui-failed"))
        .accessibilityValue(result.text)
        .accessibilityAddTraits(.isStaticText)
        .accessibilityIdentifier("editor-test-result")
    }
}

struct EditorNotices: View {
    let model: EditorModel
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        let theme = settings.theme
        if let error = model.formError {
            ErrorText(text: error)
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityIdentifier("editor-form-error")
        }
        let reasons = model.editor.snapshot.importWarnings
        if !reasons.isEmpty {
            let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
            VStack(alignment: .leading, spacing: theme.spacing(2)) {
                ForEach(Array(reasons.enumerated()), id: \.offset) { _, reason in
                    Text(reason)
                        .font(Font(theme.font(.body)))
                        .foregroundStyle(theme.color(.text))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(theme.spacing(3))
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(theme.color(.statusWarn).opacity(0.15)))
            .overlay(shape.strokeBorder(theme.color(.statusWarn), lineWidth: CGFloat(theme.metrics.separator) / displayScale))
            .accessibilityElement(children: .contain)
            .accessibilityIdentifier("editor-import-warnings")
        }
    }
}

@MainActor struct EditorFields {
    let model: EditorModel
    let theme: Theme

    private func binding(_ field: EditorModel.Field) -> Binding<String> {
        Binding { model.text(field) } set: { model.edit(field, $0) }
    }

    func input(
        _ labelID: String, _ field: EditorModel.Field, identifier: String, error: EditorField? = nil, mono: Bool = false,
        placeholder: String = "", note: String? = nil, focusOnAppear: Bool = false
    ) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            TextInput(
                labelID, text: binding(field), identifier: identifier, mono: mono, error: error.flatMap(model.fieldError),
                placeholder: placeholder, focusOnAppear: focusOnAppear
            ) { model.commit(field) }
            if let note { self.note(note) }
        }
    }

    func note(_ id: String) -> some View {
        Text(L(id))
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.textTertiary))
    }

    func labeled<Content: View>(
        _ labelID: String, identifier: String, error: EditorField?, @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(L(labelID))
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .accessibilityHidden(true)
            content()
            fieldError(error, identifier: identifier)
        }
    }

    @ViewBuilder func fieldError(_ field: EditorField?, identifier: String) -> some View {
        if let message = field.flatMap(model.fieldError) {
            ErrorText(text: message, role: .small)
                .accessibilityIdentifier("\(identifier)-error")
                .id("\(identifier)-error")
        }
    }

    func warning(_ labelID: String, identifier: String) -> some View {
        Text(L(labelID))
            .font(Font(theme.font(.small)))
            .foregroundStyle(theme.color(.statusWarn))
            .accessibilityIdentifier(identifier)
    }

    func password(_ snapshot: EditorSnapshot, note: Bool = false) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(alignment: .bottom, spacing: theme.spacing(2)) {
                TextInput(
                    "ui-auth-password", text: Binding { model.password.value } set: { model.typePassword($0) },
                    identifier: "editor-password", secure: true,
                    placeholder: snapshot.hasPassword ? L("ui-editor-password-saved") : ""
                ) { model.commitPassword() }
                if snapshot.hasPassword {
                    Button(L("ui-editor-password-clear")) { model.clearPassword() }
                        .buttonStyle(RokanButtonStyle(kind: .secondary))
                        .accessibilityIdentifier("editor-password-clear")
                        .frame(height: CGFloat(theme.metrics.h32))
                }
            }
            if note { self.note("ui-editor-password-note") }
        }
    }
}

struct DeploymentState: View {
    let status: DeploymentStatus
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        ViewThatFits(in: .horizontal) {
            HStack(spacing: theme.spacing(2)) { parts }
            VStack(alignment: .leading, spacing: 0) { parts }
        }
        .font(Font(theme.font(.small)))
        .foregroundStyle(theme.color(EditorModel.outcomeColor(status.outcome)))
    }

    @ViewBuilder private var parts: some View {
        Text(status.write)
        Text(status.verify)
    }
}

struct RevokeNotes: View {
    let status: DeploymentStatus
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        if let revoke = status.revoke {
            Text(revoke)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(EditorModel.outcomeColor(status.outcome)))
        }
        ForEach(Array(status.revokeNotes.enumerated()), id: \.offset) { _, note in
            Text(note)
                .font(Font(theme.font(.small)))
                .foregroundStyle(theme.color(.textSecondary))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

private struct ClearSheet: NSViewRepresentable {
    @Binding var covered: Bool

    func makeNSView(context: Context) -> Probe { Probe { covered = $0 } }
    func updateNSView(_ view: Probe, context: Context) {}

    final class Probe: NSView {
        private let cover: @MainActor (Bool) -> Void
        private var shown: NSKeyValueObservation?
        private var restore: (@MainActor () -> Void)?

        init(cover: @escaping @MainActor (Bool) -> Void) {
            self.cover = cover
            super.init(frame: .zero)
        }

        required init?(coder: NSCoder) {
            nil
        }

        override func viewWillMove(toWindow next: NSWindow?) {
            super.viewWillMove(toWindow: next)
            shown = nil
            NotificationCenter.default.removeObserver(self)
            restore?()
            restore = nil
        }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            guard let window else { return }
            let (background, shadow) = (window.backgroundColor, window.hasShadow)
            restore = { [weak self, weak window] in
                window?.backgroundColor = background
                window?.hasShadow = shadow
                self?.backings.forEach { $0.isHidden = false }
            }
            window.backgroundColor = .clear
            window.hasShadow = false
            shown = window.observe(\.isVisible, options: .initial) { [weak self] _, _ in
                MainActor.assumeIsolated { self?.backings.forEach { $0.isHidden = true } }
            }
            let center = NotificationCenter.default
            center.addObserver(self, selector: #selector(willCover), name: NSWindow.willBeginSheetNotification, object: window)
            center.addObserver(self, selector: #selector(uncovered), name: NSWindow.didEndSheetNotification, object: window)
        }

        @objc private func willCover() {
            cover(true)
            let before = layers
            Task { layers.filter { !before.contains($0) }.forEach { $0.isHidden = true } }
        }

        @objc private func uncovered() { cover(false) }

        private var layers: [NSView] { window?.contentView?.superview?.subviews ?? [] }
        private var backings: [NSView] { layers.filter { $0 is NSVisualEffectView } }
    }
}
