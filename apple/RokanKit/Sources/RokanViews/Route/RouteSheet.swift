// The core decides what is tested and writes every text about it. The dialog holds only what is being typed: an address
// or a port counts on Return and when its field loses the focus, an empty address counts as a cancelled one. The address
// field takes the place of the menu button and claims the focus through AppKit: SwiftUI drops a focus request while the
// list that is closing still holds the focus.
//
// Closing ends the test at once, before the sheet has left, so the last content stays in place while it leaves.
// Return belongs to an open menu and to a text that is not entered yet, otherwise it presses the Done button. The focus
// alone does not decide it, because AppKit puts the focus into the port field of a dialog that opens with one. Escape
// is a shortcut for the same reason: an exit command only arrives while something in the dialog has the focus.
// Views take the parts of the snapshot that they show, not the snapshot, so a running clock redraws the title alone.
// Another question or a new round gives the table a new identity, so it begins at its first row.
// Where a small screen at a large scale leaves no room for two rows, everything between the title and the footer scrolls.
import RokanCore
import RokanKit
import SwiftUI

extension RouteEntry: Identifiable { public var id: Self { self } }

extension RoutePlace {
    var host: String? {
        if case .host(let connection) = self { connection } else { nil }
    }
}

extension RouteAction {
    var titleID: String {
        switch self {
        case .retry: "ui-retry"
        case .installAgent: "ui-manage-install"
        case .updateAgent: "ui-route-update-agent"
        case .useTcp: "ui-route-use-tcp"
        }
    }
}

struct RouteSheet: View {
    let entry: RouteEntry
    @Environment(AppModel.self) private var app
    @Environment(WindowState.self) private var window
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss
    @State private var last: RouteSnapshot?
    @State private var round = 0
    @State private var listOpen = false
    @State private var address: String?
    @State private var port: String?

    var body: some View {
        let theme = settings.theme
        let route = last ?? app.route.snapshot
        FormDialog(
            title: L("ui-route-title"), subtitle: route?.statusText, close: close, width: .comparison, maxWidth: window.size.width,
            height: min(36 * theme.spacing(4), window.size.height - 2 * theme.spacing(5)), escape: address == nil
        ) {
            if let route {
                RoutePage {
                    HStack(alignment: .bottom, spacing: theme.spacing(1)) {
                        RoutePlaceField(end: false, places: route.starts, selected: route.start, address: .constant(nil))
                        IconButton(symbol: .arrowsLeftRight, label: L("ui-route-swap"), action: { app.route.update { $0.swap() } }, identifier: "route-swap")
                            .disabled(!route.canSwap)
                        RoutePlaceField(end: true, places: route.ends, selected: route.end, address: $address)
                        RouteMethodField(tcp: route.tcp, port: route.port, error: route.portValid ? nil : route.hint?.text, draft: $port)
                            .padding(.leading, theme.spacing(1))
                    }
                    if let missing = route.missing {
                        if route.hint != nil { RouteHintLine(hint: route.hint, side: route.selected) }
                        RouteMissingPage(missing: missing)
                    } else {
                        RouteCards(cards: route.cards, selected: route.selected)
                        RouteHintLine(hint: route.hint, side: route.selected)
                        RouteTable(rows: route.rows)
                            .id(RouteQuestion(start: route.start, end: route.end, tcp: route.tcp, port: route.port, side: route.selected, round: round))
                        RouteNetworksLine(networks: route.networks)
                    }
                }
            }
        } actions: {
            if let route, route.missing == nil {
                RouteCopy().disabled(!route.canCopy)
                if let note = route.copyNote {
                    Text(note).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                }
                Spacer(minLength: 0)
                Button(L(route.running ? "ui-forward-action-stop" : "ui-route-restart")) {
                    if !route.running { round += 1 }
                    app.route.update { route.running ? $0.stop() : $0.restart() }
                }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
                .disabled(!route.running && !route.canRestart)
                .accessibilityIdentifier(route.running ? "route-stop" : "route-restart")
            }
            Button(L("ui-done"), action: close)
                .buttonStyle(RokanButtonStyle(kind: .primary))
                .keyboardShortcut(address != nil || port != nil || listOpen ? nil : .defaultAction)
                .accessibilityIdentifier("route-done")
        }
        .dropdownHost()
        .backgroundPreferenceValue(DropdownKey.self) { request in
            Color.clear.onChange(of: request != nil, initial: true) { _, open in listOpen = open }
        }
        .onAppear {
            app.route.update { $0.open(entry: entry) }
            if app.route.snapshot == nil { dismiss() }
        }
    }

    private func close() {
        last = app.route.snapshot
        app.route.update { $0.close() }
        dismiss()
    }
}

private struct RouteQuestion: Hashable {
    let start: RoutePlace
    let end: RoutePlace
    let tcp: Bool
    let port: String
    let side: RouteSide
    let round: Int
}

private struct RoutePage<Content: View>: View {
    @ViewBuilder let content: () -> Content
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let least = CGFloat(3 * theme.metrics.h56 + 2 * theme.metrics.h24 + 2 * theme.metrics.h28) + 4 * theme.spacing(2)
        GeometryReader { room in
            ScrollView {
                VStack(spacing: theme.spacing(2), content: content)
                    .frame(height: max(room.size.height, least), alignment: .top)
                    .overlayScrollers()
            }
            .scrollBounceBehavior(.basedOnSize)
            .scrollClipDisabled(room.size.height >= least)
        }
    }
}

private struct RoutePlaceField: View {
    private static let local = "local", typed = "address", type = "type"

    let end: Bool
    let places: [RouteChoice]
    let selected: RoutePlace
    @Binding var address: String?
    @Environment(AppModel.self) private var app

    private var choices: [Choice<String>] {
        let id = end ? "route-end" : "route-start"
        var choices = places.map { place in
            Choice(
                value: place.place.host ?? Self.local, title: place.name, identifier: "\(id)-\(place.place.host ?? Self.local)",
                dot: place.connected.map { $0 ? .filled(.statusOk) : .hollow(.textTertiary) },
                spoken: place.connected.map { L($0 ? "ui-host-status-connected" : "ui-host-status-idle") },
                leadingIcon: place.connected == nil ? .terminalWindow : nil
            )
        }
        guard end else { return choices }
        if case .address(let text) = selected {
            choices.append(Choice(value: Self.typed, title: text, identifier: "\(id)-typed", leadingIcon: .globe))
        }
        choices.append(Choice(value: Self.type, title: L("ui-route-type-address"), identifier: "\(id)-address", actionIcon: .pencilSimple))
        return choices
    }

    private var value: String {
        switch selected {
        case .local: Self.local
        case .host(let connection): connection
        case .address: Self.typed
        }
    }

    var body: some View {
        let title = end ? "ui-route-end" : "ui-route-start"
        LabeledField(title: L(title)) {
            if let address {
                CommandField(
                    text: address, placeholder: L("ui-route-address-placeholder"), identifier: "route-address", focusOnAppear: true, onEndEditing: enter
                ) {
                    self.address = $0
                } command: { selector in
                    switch selector {
                    case #selector(NSResponder.insertNewline(_:)): enter()
                    case #selector(NSResponder.cancelOperation(_:)): self.address = nil
                    default: return false
                    }
                    return true
                }
                .accessibilityLabel(L(title))
                .accessibilityIdentifier("route-address")
            } else {
                Dropdown(titleID: title, identifier: end ? "route-end" : "route-start", choices: choices, selected: value, fills: true, pick: pick)
            }
        }
    }

    private func pick(_ value: String) {
        guard value != Self.type else {
            if case .address(let text) = selected { address = text } else { address = "" }
            return
        }
        let place = value == Self.local ? RoutePlace.local : .host(connection: value)
        app.route.update { end ? $0.setEnd(place: place) : $0.setStart(place: place) }
    }

    private func enter() {
        guard let text = address else { return }
        address = nil
        if !text.isEmpty { app.route.update { $0.setEnd(place: .address(text: text)) } }
    }
}

private struct RouteMethodField: View {
    let tcp: Bool
    let port: String
    let error: String?
    @Binding var draft: String?
    @Environment(AppModel.self) private var app
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(alignment: .bottom, spacing: theme.spacing(1)) {
            LabeledField(title: L("ui-route-method")) {
                SegControl(labelID: "ui-route-method", choices: [
                    Choice(value: false, title: "ICMP", identifier: "route-icmp"), Choice(value: true, title: "TCP", identifier: "route-tcp"),
                ], selected: tcp) { tcp in app.route.update { $0.setTcp(tcp: tcp) } }
            }
            if tcp {
                TextInput(
                    "ui-editor-port", text: Binding { draft ?? port } set: { draft = $0 == port ? nil : $0 }, identifier: "route-port", mono: true,
                    error: error, showsError: false, commit: enter
                )
                .frame(width: 2 * CGFloat(theme.metrics.h40))
            }
        }
        .fixedSize()
    }

    private func enter() {
        guard let text = draft else { return }
        draft = nil
        app.route.update { $0.setPort(text: text) }
    }
}

private struct RouteMissingPage: View {
    let missing: RouteMissing
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(1)) {
            Text(missing.title).font(Font(theme.font(.title))).foregroundStyle(theme.color(.textEmphasis))
            Text(missing.text).font(Font(theme.font(.body))).foregroundStyle(theme.color(.textTertiary))
            if let failure = missing.failure { ErrorText(text: failure).accessibilityIdentifier("route-failure") }
            Group {
                if missing.installing {
                    Spinner().frame(height: CGFloat(theme.metrics.h32)).accessibilityIdentifier("route-installing")
                } else if let action = missing.action {
                    RouteActionButton(action: action, side: .out, size: .regular)
                }
            }
            .padding(.top, theme.spacing(1))
        }
        .multilineTextAlignment(.center)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("route-missing")
    }
}

struct RouteActionButton: View {
    let action: RouteAction
    let side: RouteSide
    var direction: String?
    var size = ControlSize.compact
    @Environment(AppModel.self) private var app

    private var identifier: String {
        switch action {
        case .retry: "route-retry"
        case .installAgent, .updateAgent: "route-install"
        case .useTcp: "route-use-tcp"
        }
    }

    var body: some View {
        Button(L(action.titleID)) {
            switch action {
            case .retry: app.route.update { $0.retry(side: side) }
            case .installAgent, .updateAgent: app.route.installAgent(side)
            case .useTcp: app.route.update { $0.setTcp(tcp: true) }
            }
        }
        .buttonStyle(RokanButtonStyle(kind: .secondary, size: size))
        .fixedSize()
        .accessibilityLabel([L(action.titleID), direction].compactMap(\.self).joined(separator: ", "))
        .accessibilityIdentifier(identifier)
    }
}

private struct RouteCopy: View {
    @Environment(AppModel.self) private var app
    @Environment(\.pasteboard) private var pasteboard

    var body: some View {
        Button { app.route.copy(to: pasteboard) } label: { Label(L("ui-bench-copy"), icon: .copy) }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
            .accessibilityIdentifier("route-copy")
    }
}
