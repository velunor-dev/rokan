// The dialogs of installing, updating and taking away plugins. They stand over the page that asked for them: the plugins
// page or the management page of a host. The core judges the hosts, counts down and words the buttons; a dialog keeps its
// ticket meanwhile. The reader is a child of that ticket. Its selection is independent of the button that receives focus on
// return. Give only the initial Cancel or the returning file button focus without Full Keyboard Access.
// Return belongs to the open list of versions. Only the body scrolls, so the buttons stay inside the window.
import RokanCore
import RokanKit
import SwiftUI

struct PluginsPresentation: ViewModifier {
    @Environment(PluginsStore.self) private var plugins

    func body(content: Content) -> some View {
        let shown = plugins.dialog?.id
        content
            .overlay { Scrim(shown: shown != nil) }
            .sheet(item: Binding(get: { plugins.dialog }, set: { next in
                if next == nil, let shown { plugins.update { $0.close(ticket: shown) } }
            })) { dialog in
                PluginsSheet(ticket: dialog.id).id(dialog.id)
            }
    }
}

struct PluginsSheet: View {
    let ticket: UInt64
    @Environment(PluginsStore.self) private var plugins

    private func close() { plugins.update { $0.close(ticket: ticket) } }

    var body: some View {
        if let dialog = plugins.dialog, dialog.id == ticket {
            switch dialog {
            case .install(let install):
                PluginInstallDialog(install: install)
            case .files(let files):
                PluginReader(files: files, initial: files.files.first?.index, shown: { plugins.dialog?.id == ticket },
                             load: { await plugins.file(ticket: ticket, index: $0) }, back: close)
            case .remove(_, let title, let message, let action):
                ConfirmDialog(title: title, description: message, action: action, danger: false, identifier: "plugin-remove", cancel: close) {
                    plugins.update { $0.answer(ticket: ticket, accept: true, ports: []) }
                }
            case .refused(_, let title, let message, let raw):
                ConfirmDialog(title: title, description: message, action: L("ui-close"), danger: false, identifier: "plugin-refused",
                              cancelTitle: nil, detail: raw.map { AnyView(PanelOutput(text: $0)) }, cancel: close, confirm: close)
            }
        }
    }
}

struct PluginInstallDialog: View {
    let install: PluginInstall
    @Environment(PluginsStore.self) private var plugins
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @State private var ports: Set<UInt32> = []
    @State private var reader: PluginFileRow?
    @State private var opener: UInt32?
    @State private var listOpen = false
    private enum Focus: Hashable { case cancel, file(UInt32) }
    @FocusState private var focus: Focus?
    private var theme: Theme { settings.theme }
    private var confirm: PluginConfirm { install.confirm }

    private func cancel() { plugins.update { $0.close(ticket: confirm.ticket) } }

    var body: some View {
        FormDialog(title: confirm.title, close: cancel, width: confirm.wide ? .medium : .small, windowHeight: window.size.height) {
            if !install.targets.isEmpty { targets }
            if let versions = install.versions { version(versions) }
            if !confirm.facts.isEmpty { facts }
            if !confirm.warnings.isEmpty { warnings }
            if !confirm.effects.isEmpty { effects } else if !confirm.wide { filesButton }
            if !confirm.ports.isEmpty || confirm.portsNote != nil { portChoices }
            if confirm.wide { files }
        } actions: {
            if let footer = confirm.footer { quiet(footer) }
            Spacer(minLength: 0)
            Button(L("ui-cancel"), role: .cancel, action: cancel)
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(listOpen ? nil : .defaultAction)
                .focusable(interactions: opener == nil ? .edit : .activate)
                .focused($focus, equals: .cancel)
                .accessibilityIdentifier("plugin-cancel")
            Button {
                plugins.update { $0.answer(ticket: confirm.ticket, accept: true, ports: ports.sorted()) }
            } label: { Text(verbatim: confirm.action) }
            .buttonStyle(RokanButtonStyle(kind: .primary))
            .disabled(!confirm.ready)
            .accessibilityLabel(Text(verbatim: confirm.spokenAction))
            .accessibilityIdentifier("plugin-confirm")
        }
        .defaultFocus($focus, opener.map(Focus.file) ?? .cancel, priority: .userInitiated)
        .initialDialogFocus { if opener == nil { focus = .cancel } }
        .onChange(of: confirm.spoken, initial: true) {
            if let spoken = confirm.spoken { AccessibilityNotification.Announcement(spoken).post() }
        }
        .onChange(of: confirm.ports.filter(\.offered).map(\.index)) { _, offered in ports.formIntersection(offered) }
        .onChange(of: confirm.ready) {
            if confirm.ready { AccessibilityNotification.Announcement(L("plugin-view-ready")).post() }
        }
        .sheet(item: $reader, onDismiss: {
            if let opener { focus = .file(opener) }
        }) { file in
            let ticket = confirm.ticket
            PluginReader(files: confirm.files, initial: file.index, shown: { plugins.dialog?.id == ticket },
                         load: { await plugins.file(ticket: ticket, index: $0) }) { reader = nil }
        }
        .dropdownHost()
        .backgroundPreferenceValue(DropdownKey.self) { request in
            Color.clear.onChange(of: request != nil, initial: true) { _, open in listOpen = open }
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

    private var targets: some View {
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
                heading(install.targetTitle)
                quiet(install.targetCount).offset(y: CGFloat(theme.metrics.groupOffset)).accessibilityIdentifier("plugin-target-count")
            }
            VStack(spacing: 0) {
                ForEach(install.targets.indexed, id: \.element.host) { index, target in
                    row(target).overlay(alignment: .top) {
                        if index > 0 { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
                    }
                }
            }
            .background(theme.color(.panel), in: shape)
            .overlay(shape.strokeBorder(theme.color(.hairline), lineWidth: CGFloat(theme.metrics.separator)).allowsHitTesting(false))
        }
    }

    // The words of a row lie over the checkbox, which dims all that it holds when it is disabled, the reason too.
    private func row(_ target: PluginTarget) -> some View {
        Toggle(isOn: Binding(get: { target.on }, set: { on in
            plugins.update { $0.setTarget(ticket: confirm.ticket, host: target.host, on: on) }
        })) {
            Color.clear.frame(height: CGFloat(theme.metrics.h32))
        }
        .toggleStyle(RokanCheckbox())
        .disabled(target.blocked)
        .overlay(alignment: .leading) {
            HStack(spacing: theme.spacing(1)) {
                StatusDot(state: DotState(target.dot))
                Text(verbatim: target.name).truncationMode(.middle).rokanTooltip(target.name, when: .truncated)
                    .frame(width: 4 * CGFloat(theme.metrics.h36), alignment: .leading)
                    .foregroundStyle(theme.color(target.blocked ? .textTertiary : .text))
                Group {
                    Text(verbatim: target.os).frame(width: 4 * CGFloat(theme.metrics.h28), alignment: .leading)
                    Text(verbatim: target.note).frame(maxWidth: .infinity, alignment: .leading)
                }
                .foregroundStyle(theme.color(target.blocked ? .textTertiary : .textSecondary)).numeric()
            }
            .font(Font(theme.font(.body))).lineLimit(1)
            .padding(.leading, CGFloat(theme.metrics.h24) + theme.spacing(1))
            .allowsHitTesting(false).accessibilityHidden(true)
        }
        .padding(.horizontal, theme.spacing(1))
        .rokanTooltip(target.detail ?? target.note, when: target.detail == nil ? .truncated : .always)
        .accessibilityLabel(Text(verbatim: [target.name, target.os, target.detail ?? target.note].filter { !$0.isEmpty }.joined(separator: ", ")))
        .accessibilityIdentifier("plugin-target-\(target.host)")
    }

    private func version(_ versions: PluginVersions) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(0)) {
            LabeledField(title: versions.label) {
                Dropdown(titleID: versions.label, identifier: "plugin-version", choices: versions.choices.map { choice in
                    Choice(value: "\(choice.index)", title: choice.title, identifier: "plugin-version-\(choice.index)")
                }, selected: "\(versions.selected)", fills: true) { value in
                    guard let index = UInt32(value) else { return }
                    plugins.update { $0.setVersion(ticket: confirm.ticket, index: index) }
                }
            }
            quiet(versions.hint)
        }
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
            FactSections(sections: [FactSection(facts: confirm.effects.map(fact))], labelWidth: 4 * theme.spacing(6), tail: confirm.wide ? nil : filesButton)
        }
    }

    private var filesButton: AnyView? {
        confirm.files.files.first.map { file in
            AnyView(open(file, title: L("plugin-list-files"), identifier: "plugin-files"))
        }
    }

    private func open(_ file: PluginFileRow, title: String, identifier: String) -> some View {
        Button(title) {
            opener = file.index
            reader = file
        }
        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
        .focusable(interactions: opener == file.index ? .edit : .activate)
        .focused($focus, equals: .file(file.index)).fixedSize()
        .id(opener == file.index)
        .accessibilityIdentifier(identifier)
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
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
                heading(L("plugin-view-files"))
                quiet(confirm.filesNote).offset(y: CGFloat(theme.metrics.groupOffset))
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
                    open(file, title: L("plugin-view-file"), identifier: "plugin-file-\(file.index)")
                        .accessibilityHint(Text(verbatim: file.path))
                }
                .frame(minHeight: CGFloat(theme.metrics.h32))
                .overlay(alignment: .top) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            }
        }
    }
}
