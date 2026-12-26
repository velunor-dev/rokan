// Forward editor shared by the page and connection sheet. Match the originating presentation on dismissal
// while Rust handles selection on save. Leave Return and Escape to any open dropdown.
// A temporary bind checks only the selected address. It never listens or reserves a port for startup.
// shortcut: the host dropdown lists every connection, hard to find among many; switch to a searchable picker once users
// report it.
import Darwin
import RokanCore
import RokanKit
import SwiftUI

@MainActor @Observable final class ForwardSheetModel {
    let store: ForwardsStore
    private(set) var hosts: [Choice<String>] = []
    private(set) var failure: StoreError?
    private(set) var saving = false
    @ObservationIgnored private var last: ForwardEdit?

    private let inUse: (String, UInt16) -> Bool
    private var externalConflict = false

    init(store: ForwardsStore, inUse: @escaping (String, UInt16) -> Bool) {
        self.store = store
        self.inUse = inUse
        last = store.editing
        checkPort()
    }

    private var edit: ForwardEdit? { store.editing ?? last }

    var input: ForwardInput {
        edit?.input
            ?? ForwardInput(connection: "", name: "", kind: .local, bind: "", port: "", targetHost: "", targetPort: "", autoStart: false)
    }

    var isNew: Bool { edit?.id == nil }

    var lockedHost: Bool { edit?.lockedHost ?? false }

    var showsTarget: Bool { input.kind != .dynamic }

    var bindIsChoice: Bool { input.kind != .remote }

    private var check: ForwardPortCheck {
        _ = store.snapshot.listVersion
        return store.forwards.portCheck(input: input, id: edit?.id, occupied: externalConflict)
    }

    func checkPort() {
        let result = check
        externalConflict = result.probe.map { inUse(result.bind, $0) } == true
    }

    var conflict: String? { check.conflict }

    var portError: String? { check.note }

    var error: String? { failure?.message }

    func error(_ field: ForwardField) -> String? { failure?.kind == .forward(field) ? error : nil }

    var preview: ForwardPreview { store.preview(input) }

    var hostName: String { hosts.first { $0.value == input.connection }?.title ?? "" }

    var kinds: [Choice<ForwardKindView>] {
        [
            Choice(value: .local, title: L("ui-forward-kind-local"), identifier: "forward-kind-local", help: ForwardKindView.local.about),
            Choice(value: .remote, title: L("ui-forward-kind-remote"), identifier: "forward-kind-remote", help: ForwardKindView.remote.about),
            Choice(value: .dynamic, title: L("ui-forward-kind-dynamic"), identifier: "forward-kind-dynamic", help: ForwardKindView.dynamic.about),
        ]
    }

    var binds: [Choice<String>] {
        ["127.0.0.1", "::1"].map { Choice(value: $0, title: $0, identifier: "forward-bind-\($0)") }
    }

    func loadHosts() async {
        switch await store.hostChoices() {
        case .success(let choices):
            hosts = choices.map { Choice(value: $0.id, title: $0.name, identifier: "forward-host-\($0.id)") }
        case .failure(let failure):
            hosts = []
            if self.failure == nil { self.failure = failure }
        }
    }

    func change(_ apply: (inout ForwardInput) -> Void) {
        guard !saving, var input = store.editing?.input else { return }
        let previous = input
        apply(&input)
        failure = nil
        store.update(input)
        last = store.editing
        if previous.port != input.port || previous.bind != input.bind || previous.kind != input.kind { checkPort() }
    }

    @discardableResult func save() -> Task<Bool, Never> {
        guard !saving, let edit = store.editing else { return Task { false } }
        checkPort()
        guard conflict == nil else { return Task { false } }
        last = edit
        saving = true
        failure = nil
        return Task {
            defer { saving = false }
            switch await store.saveEdit(edit) {
            case .success: return true
            case .failure(let failure):
                if store.editing?.session == edit.session { self.failure = failure }
                return false
            }
        }
    }
}

struct ForwardSheet: View {
    @Environment(\.controlActiveState) private var active
    @State private var model: ForwardSheetModel
    let maxHeight: CGFloat
    @Environment(SettingsStore.self) private var settings
    @Environment(\.displayScale) private var displayScale
    @State private var contentHeight: CGFloat = 0
    @State private var footerHeight: CGFloat = 0
    @State private var listOpen = false

    init(model: ForwardSheetModel, maxHeight: CGFloat) {
        _model = State(initialValue: model)
        self.maxHeight = maxHeight
    }

    var body: some View {
        let theme = settings.theme
        VStack(spacing: 0) {
            SheetHeader(title: model.isNew ? L("ui-forward-new") : L("ui-forward-title-edit"),
                        closeIdentifier: "forward-close", canClose: !model.saving) {
                model.store.cancelEdit()
            } accessory: {
                EmptyView()
            }
            .overlay(alignment: .bottom) { theme.color(.hairline).frame(height: CGFloat(theme.metrics.separator)) }
            ScrollView {
                form
                    .disabled(model.saving)
                    .padding(theme.spacing(4))
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { contentHeight = $0 }
                    .overlayScrollers()
            }
            .frame(height: max(min(contentHeight, maxHeight - footerHeight - CGFloat(theme.metrics.h56)), 0))
            Rectangle()
                .fill(theme.color(.separator))
                .frame(height: CGFloat(theme.metrics.separator) / displayScale)
            footer
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { footerHeight = $0 }
        }
        .frame(width: CGFloat(theme.metrics.sheetWidth) * 0.75)
        .floating()
        .background {
            Button { model.save() } label: { EmptyView() }
                .keyboardShortcut("s", modifiers: .command)
                .focusable(false)
                .opacity(0)
                .accessibilityHidden(true)
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("forward-sheet")
        .dropdownHost()
        .backgroundPreferenceValue(DropdownKey.self) { request in
            Color.clear.onChange(of: request != nil, initial: true) { _, open in listOpen = open }
        }
        .task { await model.loadHosts() }
        .onChange(of: active) { if active == .key { model.checkPort() } }
    }

    private func binding<Value>(_ field: WritableKeyPath<ForwardInput, Value>) -> Binding<Value> {
        Binding { model.input[keyPath: field] } set: { value in model.change { $0[keyPath: field] = value } }
    }

    private var form: some View {
        let theme = settings.theme
        let input = model.input
        let portWidth = CGFloat(theme.metrics.sheetWidth) / 5
        return VStack(alignment: .leading, spacing: theme.spacing(3)) {
            LabeledField(title: L("ui-forward-kind")) {
                SegControl(labelID: "ui-forward-kind", choices: model.kinds, selected: input.kind) { kind in model.change { $0.kind = kind } }
                    .accessibilityElement(children: .contain)
                    .accessibilityLabel(L("ui-forward-kind"))
                    .accessibilityIdentifier("forward-kind")
            }
            diagram
            TextInput("forwards-column-name", text: binding(\.name), identifier: "forward-name", focusOnAppear: true)
            LabeledField(title: L("ui-forward-host")) {
                Dropdown(
                    titleID: "ui-forward-host", identifier: "forward-host", choices: model.hosts,
                    selected: model.hostName.isEmpty ? L("ui-forward-host-placeholder") : input.connection
                ) { connection in model.change { $0.connection = connection } }
                .disabled(model.lockedHost)
                .overlay {
                    if model.error(.host) != nil {
                        RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
                            .strokeBorder(theme.color(.statusAlert), lineWidth: CGFloat(theme.metrics.separator))
                            .allowsHitTesting(false)
                    }
                }
                if let error = model.error(.host) { ErrorText(text: error) }
            }
            VStack(alignment: .leading, spacing: theme.spacing(1)) {
                HStack(alignment: .top, spacing: theme.spacing(2)) {
                    if model.bindIsChoice {
                        LabeledField(title: L("ui-forward-detail-listen-local")) {
                            Dropdown(titleID: "ui-forward-detail-listen-local", identifier: "forward-bind", choices: model.binds, selected: input.bind) { bind in
                                model.change { $0.bind = bind }
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading).rokanTooltip(L("ui-tip-forward-bind"))
                    } else {
                        TextInput("ui-forward-bind", text: binding(\.bind), identifier: "forward-bind", mono: true,
                              error: model.error(.bind)).rokanTooltip(L("ui-tip-forward-bind"))
                    }
                    TextInput("ui-forward-port", text: binding(\.port), identifier: "forward-port", mono: true,
                              error: model.conflict ?? model.error(.port))
                        .frame(width: portWidth)
                }
                if !model.bindIsChoice {
                    Text(L("ui-forward-bind-remote-note"))
                        .font(Font(theme.font(.small)))
                        .foregroundStyle(theme.color(.textTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if model.showsTarget {
                HStack(alignment: .top, spacing: theme.spacing(2)) {
                    TextInput("ui-forward-target-host", text: binding(\.targetHost), identifier: "forward-target-host", mono: true,
                              error: model.error(.targetHost))
                    TextInput("ui-forward-target-port", text: binding(\.targetPort), identifier: "forward-target-port", mono: true,
                              error: model.error(.targetPort))
                        .frame(width: portWidth)
                }
            }
            HStack(spacing: theme.spacing(2)) {
                Text(L("ui-forward-auto-start"))
                    .font(Font(theme.font(.body)))
                    .foregroundStyle(theme.color(.text))
                    .accessibilityHidden(true)
                Spacer()
                Toggle(L("ui-forward-auto-start"), isOn: binding(\.autoStart))
                    .toggleStyle(RokanToggle())
                    .labelsHidden()
                    .accessibilityIdentifier("forward-auto-start")
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var diagram: some View {
        let theme = settings.theme
        let preview = model.preview
        return HStack(spacing: theme.spacing(3)) {
            node(preview.from)
            Image(icon: .arrowRight).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                .foregroundStyle(theme.color(.textTertiary))
            node(preview.to)
        }
        .padding(theme.spacing(3))
        .background(theme.color(.background), in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(preview.description)
        .accessibilityIdentifier("forward-preview")
    }

    private func node(_ node: ForwardNode) -> some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(node.title)
                .font(Font(theme.font(.body)))
                .foregroundStyle(theme.color(.textEmphasis))
            Text(node.address.isEmpty ? MonitorDisplay.dash : node.address)
                .font(Font(theme.font(.mono)))
                .foregroundStyle(theme.color(.textSecondary))
        }
        .lineLimit(1)
        .truncationMode(.middle)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var footer: some View {
        let theme = settings.theme
        return HStack(spacing: theme.spacing(2)) {
            if let error = model.portError ?? model.error {
                ErrorText(text: error)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityIdentifier("forward-sheet-error")
            }
            Spacer()
            Button(L("ui-cancel")) { model.store.cancelEdit() }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .keyboardShortcut(listOpen ? nil : .cancelAction)
                .disabled(model.saving)
                .accessibilityIdentifier("forward-cancel")
            ActionButton("ui-save", icon: nil, identifier: "forward-save", busy: model.saving, error: nil) {
                model.save()
            }
            .disabled(model.conflict != nil)
            .keyboardShortcut(listOpen ? nil : .defaultAction)
            .buttonStyle(RokanButtonStyle(kind: .primary))
        }
        .padding(theme.spacing(4))
    }
}

extension View {
    func forwardSheet(origin: ForwardOrigin) -> some View {
        modifier(ForwardSheetPresenter(origin: origin))
    }
}

private struct ForwardSheetPresenter: ViewModifier {
    let origin: ForwardOrigin
    @Environment(ForwardsStore.self) private var forwards
    @Environment(WindowState.self) private var window

    private static func inUse(_ host: String, _ port: UInt16) -> Bool {
        guard host == "127.0.0.1" || host == "::1" else { return false }
        var hints = addrinfo()
        hints.ai_flags = AI_NUMERICHOST | AI_NUMERICSERV
        hints.ai_socktype = SOCK_STREAM
        var result: UnsafeMutablePointer<addrinfo>?
        guard getaddrinfo(host, String(port), &hints, &result) == 0, let result else { return false }
        defer { freeaddrinfo(result) }
        let address = result.pointee
        let fd = socket(address.ai_family, address.ai_socktype, address.ai_protocol)
        guard fd >= 0 else { return false }
        defer { Darwin.close(fd) }
        return Darwin.bind(fd, address.ai_addr, address.ai_addrlen) != 0 && errno == EADDRINUSE
    }

    func body(content: Content) -> some View {
        content
            .sheet(isPresented: Binding {
                forwards.editing?.origin == origin
            } set: { shown in
                if !shown, forwards.editing?.origin == origin { forwards.cancelEdit() }
            }) {
                ForwardSheet(model: ForwardSheetModel(store: forwards, inUse: Self.inUse), maxHeight: window.size.height * 0.85)
            }
    }
}
