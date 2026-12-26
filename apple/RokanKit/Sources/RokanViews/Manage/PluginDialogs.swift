// A sheet keeps its original ticket while the model publishes countdown changes. The reader is
// a child of that ticket. Its selection is independent of the button that receives focus on return.
// Give only the initial Cancel or the returning file button focus without Full Keyboard Access.
// Only the body scrolls. Measure the space taken by the rest of a confirmation so wrapped titles,
// descriptions and large option lists leave the buttons inside the window.
import RokanCore
import RokanKit
import SwiftUI

struct PluginSheet: View {
    let ticket: UInt64
    @Environment(ManageStore.self) private var store

    var body: some View {
        if let dialog = store.plugins.dialog, dialog.id == ticket {
            switch dialog {
            case .install(let confirm):
                PluginInstall(confirm: confirm)
            case .uninstall(let confirm):
                PluginUninstall(confirm: confirm)
            case .files(let files):
                PluginReader(files: files, initial: files.files.first?.index) { store.closePluginDialog(dialog) }
            case .refused(_, let title, let message, let raw, let action, let refresh):
                ConfirmDialog(title: title, description: message, action: action, danger: false, identifier: "plugin-refused",
                              cancelTitle: nil, detail: raw.map { AnyView(PanelOutput(text: $0)) },
                              cancel: { store.closePluginDialog(dialog) }) {
                    guard store.plugins.dialog?.id == ticket else { return }
                    store.closePluginDialog(dialog)
                    if refresh { store.refreshPlugins() }
                }
            case .action(let form):
                if let draft = store.plugins.draft, draft.ticket == ticket {
                    PluginFormView(form: form, draft: draft)
                }
            }
        }
    }
}

private struct PluginInstall: View {
    let confirm: PluginConfirm
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var ports: Set<UInt32> = []
    @State private var reader: PluginFileRow?
    @State private var opener: UInt32?
    @State private var height: CGFloat?
    private enum Focus: Hashable { case cancel, file(UInt32) }
    @FocusState private var focus: Focus?
    private var theme: Theme { settings.theme }

    private func cancel() { store.answerPluginInstall(confirm, accept: false, ports: []) }

    var body: some View {
        let room = window.size.height - 4 * theme.spacing(4) - CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight)
        let limit = max(CGFloat(theme.metrics.h32), room - 2 * theme.spacing(3))
        FormDialog(title: confirm.title, close: cancel, width: confirm.wide ? .medium : .small) {
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(3)) {
                    facts
                    if !confirm.warnings.isEmpty { warnings }
                    if !confirm.effects.isEmpty { effects }
                    if !confirm.ports.isEmpty || confirm.portsNote != nil { portChoices }
                    if !confirm.files.files.isEmpty { files }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .fixedSize(horizontal: false, vertical: true)
                .overlayScrollers()
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
            }
            .frame(height: min(height ?? limit, limit))
        } actions: {
            if let footer = confirm.footer { quiet(footer) }
            Spacer(minLength: 0)
            Button(L("ui-cancel"), role: .cancel, action: cancel)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(.defaultAction)
                .focusable(interactions: opener == nil ? .edit : .activate)
                .focused($focus, equals: .cancel)
                .accessibilityIdentifier("plugin-cancel")
            Button {
                store.answerPluginInstall(confirm, accept: true, ports: confirm.ports.filter { ports.contains($0.index) }.map(\.index))
            } label: { Text(verbatim: confirm.action) }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .disabled(!confirm.ready)
            .accessibilityLabel(Text(verbatim: confirm.spokenAction))
            .accessibilityIdentifier("plugin-confirm")
        }
        .defaultFocus($focus, opener.map(Focus.file) ?? .cancel, priority: .userInitiated)
        .initialDialogFocus { if opener == nil { focus = .cancel } }
        .onAppear {
            if let spoken = confirm.spoken { AccessibilityNotification.Announcement(spoken).post() }
        }
        .onChange(of: confirm.ready) {
            if confirm.ready { AccessibilityNotification.Announcement(L("plugin-view-ready")).post() }
        }
        .sheet(item: $reader, onDismiss: {
            if let opener { focus = .file(opener) }
        }) { file in
            PluginReader(files: confirm.files, initial: file.index) { reader = nil }
        }
    }

    private func quiet(_ text: String) -> some View {
        Text(verbatim: text).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
    }

    private func heading(_ text: String) -> some View {
        Text(verbatim: text).groupLabel(theme).accessibilityAddTraits(.isHeader)
    }

    private func fact(_ term: PluginTerm) -> Fact {
        Fact(label: term.label, text: term.text, unit: term.note, mono: term.mono, warn: term.warn)
    }

    private var facts: some View {
        HStack(alignment: .top, spacing: theme.spacing(6)) {
            ForEach(confirm.facts.indices, id: \.self) { index in
                let term = confirm.facts[index]
                VStack(alignment: .leading, spacing: theme.spacing(0)) {
                    quiet(term.label)
                    FactValue(fact: fact(term))
                }
            }
        }
    }

    private var warnings: some View {
        HStack(alignment: .top, spacing: theme.spacing(2)) {
            Image(icon: .warning).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.statusWarn))
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                ForEach(confirm.warnings.indices, id: \.self) { index in
                    let warning = confirm.warnings[index]
                    Text(verbatim: warning.message).font(Font(theme.font(.body, weight: .semibold)))
                        .foregroundStyle(theme.color(.statusWarn)).accessibilityAddTraits(.isHeader)
                    if let detail = warning.detail { Text(verbatim: detail) }
                }
            }
        }
        .padding(theme.spacing(2)).frame(maxWidth: .infinity, alignment: .leading)
        .background(theme.color(.statusWarn).opacity(0.08), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
    }

    private var effects: some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            heading(confirm.effectsTitle)
            FactSections(sections: [FactSection(facts: confirm.effects.map(fact))], labelWidth: 4 * theme.spacing(6))
        }
    }

    private var portChoices: some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            heading(L("plugin-view-ports"))
            ForEach(confirm.ports, id: \.index) { port in
                HStack(spacing: theme.spacing(2)) {
                    Text(verbatim: port.detail).font(Font(theme.font(.mono)))
                    quiet(port.label)
                    Spacer(minLength: 0)
                    if port.offered {
                        Checkbox(isOn: Binding(get: { ports.contains(port.index) }, set: { on in
                            if on { ports.insert(port.index) } else { ports.remove(port.index) }
                        }), label: L("plugin-view-open-port"), identifier: "plugin-port-\(port.index)")
                        .accessibilityHint(Text(verbatim: port.detail))
                    }
                }
            }
            if let note = confirm.portsNote { quiet(note) }
        }
    }

    private var files: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: theme.spacing(1)) {
                heading(L("plugin-view-files"))
                quiet(confirm.filesNote)
            }
            .padding(.bottom, theme.spacing(1))
            ForEach(confirm.files.files, id: \.index) { file in
                HStack(spacing: theme.spacing(1)) {
                    Text(verbatim: file.path).font(Font(theme.font(.mono))).frame(width: 4 * CGFloat(theme.metrics.h28), alignment: .leading)
                    quiet(file.role)
                    Spacer(minLength: 0)
                    if let mark = file.mark {
                        Text(verbatim: mark).font(Font(theme.font(.small))).foregroundStyle(theme.color(file.changed ? .statusWarn : .textTertiary))
                    }
                    quiet(file.size).numeric().fixedSize()
                    Button(L("plugin-view-file")) {
                        opener = file.index
                        reader = file
                    }
                    .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                    .focusable(interactions: opener == file.index ? .edit : .activate)
                    .focused($focus, equals: .file(file.index)).fixedSize()
                    .id(opener == file.index)
                    .accessibilityIdentifier("plugin-file-\(file.index)")
                    .accessibilityHint(Text(verbatim: file.path))
                }
                .frame(minHeight: CGFloat(theme.metrics.h32))
                .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            }
        }
    }
}

extension PluginFileRow: Identifiable { public var id: UInt32 { index } }

struct PluginReader: View {
    let files: PluginFiles
    let initial: UInt32?
    let back: @MainActor () -> Void
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.pasteboard) private var pasteboard
    @State private var selection: UInt32?
    @State private var text: String?
    @FocusState private var focused: UInt32?
    private var theme: Theme { settings.theme }

    var body: some View {
        if store.plugins.dialog?.id == files.ticket {
            let index = selection ?? initial
            let label = files.files.first { $0.index == index }?.path ?? files.title
            let room = min(window.size.height - 4 * theme.spacing(4), 15 * CGFloat(theme.metrics.h48))
            FormDialog(title: files.title, close: back, width: .reader, maxWidth: window.size.width) {
                HStack(spacing: 0) {
                    sidebar(index)
                    theme.color(.hairline).frame(width: CGFloat(theme.metrics.separator))
                    NumberedText(text: .constant(text ?? ""), editable: false, label: label, theme: theme)
                        .id(index)
                }
                .frame(height: max(CGFloat(theme.metrics.h32), room - CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight)))
                .padding(.horizontal, -theme.spacing(4)).padding(.vertical, -theme.spacing(3))
            } actions: {
                Text(verbatim: files.footer).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                Spacer(minLength: 0)
                Button { if let text { pasteboard.copy(text) } } label: { Label(L("ui-terminal-copy"), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .text)).disabled(text == nil)
                Button(L("ui-lock-back"), action: back).buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction).accessibilityIdentifier("plugin-reader-back")
            }
            .onAppear { focused = index }
            .task(id: index) {
                guard let index else { return }
                let content = await store.pluginFile(ticket: files.ticket, index: index)
                if !Task.isCancelled && store.plugins.dialog?.id == files.ticket { text = content }
            }
        }
    }

    private func select(_ index: UInt32) {
        if index != (selection ?? initial) { text = nil }
        selection = index
        focused = index
    }

    private func sidebar(_ index: UInt32?) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(files.files) { file in
                        Button { select(file.index) } label: {
                            ListRow(text: file.path, meta: file.size, compactMeta: true, mono: true)
                        }
                        .buttonStyle(.plain).focusable().focused($focused, equals: file.index)
                        .background(index == file.index ? theme.color(.selectionNav) : .clear,
                                    in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                        .accessibilityAddTraits(index == file.index ? .isSelected : [])
                    }
                }
                .padding(theme.spacing(1))
                .overlayScrollers(fade: .panelRaised)
            }
            .frame(width: 5 * CGFloat(theme.metrics.h40))
            .onChange(of: index, initial: true) { if let index { proxy.scrollTo(index) } }
            .onMoveCommand { direction in
                if let index, let next = files.files.map(\.index).neighbour(of: index, moving: direction, vertical: true) { select(next) }
            }
        }
    }
}

private struct PluginUninstall: View {
    let confirm: PluginRemoval
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var stop: Bool
    @State private var packages: Bool
    @State private var data: Bool
    @State private var dialogHeight: CGFloat = 0
    @State private var bodyHeight: CGFloat = 0
    @State private var contentHeight: CGFloat?
    private var theme: Theme { settings.theme }

    init(confirm: PluginRemoval) {
        self.confirm = confirm
        _stop = State(initialValue: confirm.stopServices.on)
        _packages = State(initialValue: confirm.removePackages.on)
        _data = State(initialValue: confirm.removeData.on)
    }

    private func answer(_ accept: Bool) {
        store.answerPluginUninstall(confirm, accept: accept, stop: stop, packages: packages, data: data)
    }

    var body: some View {
        let room = window.size.height - 4 * theme.spacing(4) - dialogHeight + bodyHeight
        let limit = max(CGFloat(theme.metrics.h32), room)
        let choices = ScrollView {
            VStack(alignment: .leading, spacing: theme.spacing(2)) {
                choice(confirm.stopServices, $stop, "plugin-stop")
                choice(confirm.removePackages, $packages, "plugin-packages")
                choice(confirm.removeData, $data, "plugin-data", alert: data)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .fixedSize(horizontal: false, vertical: true)
            .overlayScrollers()
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
        }
        .frame(height: min(contentHeight ?? limit, limit))
        .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { bodyHeight = $0 }
        ConfirmDialog(title: confirm.title, description: confirm.message, action: data ? confirm.confirmData : confirm.confirm,
                      danger: true, width: .technical, identifier: "plugin-uninstall", detail: AnyView(choices),
                      cancel: { answer(false) }, confirm: { answer(true) })
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { dialogHeight = $0 }
    }

    @ViewBuilder private func choice(_ choice: PluginChoice, _ value: Binding<Bool>, _ id: String, alert: Bool = false) -> some View {
        if choice.shown {
            Checkbox(isOn: value, label: choice.label, identifier: id, note: choice.detail, alert: alert)
        }
    }
}
