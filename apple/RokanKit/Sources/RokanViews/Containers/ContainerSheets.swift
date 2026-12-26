import RokanCore
import RokanKit
import SwiftUI

@MainActor private func submit(_ busy: Binding<Bool>, _ failure: Binding<String?>, start: () throws -> ContainerJob) {
    do {
        let job = try start()
        busy.wrappedValue = true
        Task {
            defer { busy.wrappedValue = false }
            do { _ = try await job.finish() }
            catch { failure.wrappedValue = error.message }
        }
    } catch { failure.wrappedValue = error.message }
}

struct ContainerConfirmationSheet: View {
    let request: ContainerRequest
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var volumes = false

    var body: some View {
        let confirmation = request.confirmation
        ConfirmDialog(title: confirmation.title, description: confirmation.consequence, action: confirmation.action,
                      danger: true, identifier: "container-confirm", detail: confirmation.items.isEmpty ? nil : AnyView(items)) {
            store.answer(request, accept: false)
        } confirm: {
            store.answer(request, accept: true, volumes: volumes)
        }
    }

    private var items: some View {
        let theme = settings.theme
        return VStack(alignment: .leading, spacing: theme.spacing(1)) {
            let remove = request.action == .remove(volumes: false)
            let rows = request.confirmation.items
            if remove {
                let suffix = rows.count == 1 ? " " + rows[0] : ""
                Checkbox(isOn: $volumes, label: L("ui-container-anonymous") + suffix, identifier: "container-anonymous").rokanTooltip(L("ui-tip-anonymous-volume"))
            }
            if !remove || rows.count > 1 {
                ScrollView {
                    ForEach(Array(rows.enumerated()), id: \.offset) { _, item in
                        Text(item).font(Font(theme.font(.mono))).frame(maxWidth: .infinity, alignment: .leading)
                    }
                }.frame(maxHeight: CGFloat(theme.metrics.dockMin))
            }
        }
    }
}

extension PullLayer {
    var complete: Bool { status == "Already exists" || status == "Pull complete" }

    var fraction: CGFloat {
        if complete || ["Extracting", "Verifying Checksum", "Download complete"].contains(status) { return 1 }
        guard let total, total > 0 else { return 0 }
        return min(1, CGFloat(current ?? 0) / CGFloat(total))
    }

    @MainActor var descriptionText: String {
        let text = switch status {
        case "Already exists": L("ui-container-layer-exists")
        case "Pull complete": L("ui-container-layer-done")
        case "Downloading": L("ui-container-layer-download")
        case "Download complete": L("ui-container-layer-downloaded")
        case "Waiting", "Pulling fs layer": L("ui-container-layer-wait")
        case "Extracting": L("ui-container-layer-extract")
        case "Verifying Checksum": L("ui-container-layer-verify")
        default: status
        }
        guard let total else { return text }
        let amount = status == "Downloading" && current != nil ? bytes(n: current ?? 0) + " / " : ""
        return text + " · " + amount + bytes(n: total)
    }
}

struct ContainerPullSheet: View {
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State var image: String

    var body: some View {
        let theme = settings.theme
        let progress = store.pull
        let error = progress.image == image ? progress.failure : nil
        FormDialog(title: L("containers-pull"), close: { store.sheet = nil }, width: .medium) {
            TextInput("ui-container-image", text: $image, identifier: "pull-image", mono: true, error: error,
                      placeholder: "nginx:latest", focusOnAppear: true)
                .disabled(progress.running)
            if error == nil {
                Text(L("ui-container-image-hint")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
            }
            if progress.running || (progress.ended != nil && progress.image == image) {
                ScrollView {
                    VStack(alignment: .leading, spacing: theme.spacing(2)) {
                        if !progress.layers.isEmpty {
                            let done = progress.layers.filter(\.complete).count
                            Text(L("ui-container-layers-progress", ["n": String(progress.layers.count), "done": String(done)]))
                            ForEach(progress.layers, id: \.id) { layer in
                                HStack {
                                    Text(layer.id)
                                    Spacer()
                                    Text(layer.descriptionText)
                                }
                                .padding(theme.spacing(1))
                                .background(alignment: .leading) {
                                    GeometryReader { area in
                                        theme.color(.selectionRow).frame(width: area.size.width * layer.fraction)
                                    }
                                }
                            }
                        }
                        ForEach(Array(progress.other.enumerated()), id: \.offset) { _, line in
                            Text(line).foregroundStyle(theme.color(.textSecondary))
                        }
                        if let ended = progress.ended {
                            Text(ended).foregroundStyle(theme.color(progress.success ? .statusOk : .textSecondary))
                        }
                    }.font(Font(theme.font(.mono))).textSelection(.enabled)
                }.frame(maxHeight: CGFloat(theme.metrics.centerMinHeight))
                if !progress.layers.isEmpty {
                    Text(progress.summary).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
                }
            }
        } actions: {
            Button(L(progress.running ? "ui-container-background" : "ui-cancel")) { store.sheet = nil }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            if progress.running {
                Button(L("ui-container-stop-pull")) { store.cancelPull() }.buttonStyle(RokanButtonStyle(kind: .danger))
            } else {
                Button(L(progress.image == image && progress.ended != nil ? "ui-container-repull" : "containers-pull")) {
                    store.startPull(image)
                }.buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction).disabled(image.isEmpty)
            }
        }
    }
}

struct ContainerRunSheet: View {
    private struct Pair: Identifiable {
        let id = UUID()
        var first = ""
        var second = ""
        var option = false
    }
    private enum Field { case port, env, mount }
    @Environment(ContainersStore.self) private var store
    @Environment(HostsStore.self) private var hosts
    @Environment(SettingsStore.self) private var settings
    @State var image: String
    @Environment(\.pasteboard) private var clipboard
    @State private var images: [String] = []
    @State private var name = ""
    @State private var ports: [Pair] = []
    @State private var env: [Pair] = []
    @State private var mounts: [Pair] = []
    @State private var restart = "unless-stopped"
    @State private var enter = false
    @State private var busy = false
    @State private var error: String?
    private var theme: Theme { settings.theme }
    private var spec: RunSpec {
        RunSpec(image: image, name: name,
                ports: ports.map { "\($0.first):\($0.second)" + ($0.option ? "/udp" : "/tcp") },
                env: env.map { "\($0.first)=\($0.second)" },
                mounts: mounts.map { "\($0.first):\($0.second)" + ($0.option ? ":ro" : "") }, restart: restart)
    }

    var body: some View {
        let draft = spec
        let preview = Result { try store.preview(draft) }
        let host = hosts.commandTargets().first { $0.id == store.host }.map(store.hostName) ?? ""
        FormDialog(title: L("containers-run"), close: busy ? nil : { @MainActor in store.sheet = nil }, width: .standard) {
            VStack(alignment: .leading, spacing: theme.spacing(2)) {
                ScrollView {
                    VStack(alignment: .leading, spacing: theme.spacing(3)) {
                        HStack {
                            VStack(alignment: .leading) {
                                Text(L("ui-container-image"))
                                HStack(spacing: theme.spacing(1)) {
                                    TextInput("ui-container-image", text: $image, identifier: "run-image", mono: true, placeholder: "nginx:latest", focusOnAppear: true, showsLabel: false)
                                    RokanMenu(title: L("ui-container-image")) {
                                        for tag in images {
                                            MenuEntry.choice(title: tag, checked: tag == image) { image = tag }
                                        }
                                    } label: { Image(icon: .caretDown).glyph(CGFloat(theme.metrics.iconSmall)).accessibilityLabel(L("ui-container-image")) }
                                    .disabled(images.isEmpty)
                                }
                            }
                            VStack(alignment: .leading) {
                                Text(L("ui-container-name"))
                                TextInput("ui-container-name", text: $name, identifier: "run-name", mono: true, showsLabel: false)
                            }
                        }
                        pairs($ports, kind: .port, title: L("ui-container-port-map"), add: L("ui-container-add-port"))
                        pairs($env, kind: .env, title: L("ui-container-env"), add: L("ui-container-add-env"))
                        pairs($mounts, kind: .mount, title: L("ui-container-mount-map"), add: L("ui-container-add-mount"))
                        Text(L("ui-container-restart"))
                        Dropdown(titleID: "ui-container-restart", identifier: "run-restart",
                                 choices: ["no", "always", "unless-stopped", "on-failure"].map {
                                     Choice(value: $0, title: restartLabel(policy: $0), identifier: "run-restart-\($0)")
                                 }, selected: restart) { restart = $0 }
                        HStack {
                            Text(L("ui-container-enter-after")).accessibilityHidden(true)
                            Spacer()
                            Toggle(L("ui-container-enter-after"), isOn: $enter)
                                .toggleStyle(RokanToggle()).labelsHidden().accessibilityIdentifier("run-enter")
                        }
                    }
                    .padding(.horizontal, theme.spacing(1))
                }
                Text(L("ui-container-preview", ["host": host]))
                switch preview {
                case .success(let command):
                    HStack(alignment: .top) {
                        ScrollView {
                            Text(verbatim: command).font(Font(theme.font(.mono))).textSelection(.enabled)
                                .accessibilityIdentifier("run-preview")
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .frame(maxHeight: CGFloat(theme.metrics.h32 * 3)).fixedSize(horizontal: false, vertical: true)
                        IconButton(symbol: .copy, label: L("ui-menu-copy")) { clipboard.copy(command) }
                    }.padding(theme.spacing(2)).background(theme.color(.terminal))
                case .failure(let failure):
                    if !image.isEmpty { ErrorText(text: failure.message) }
                }
            }
            .font(Font(theme.font(.body)))
            .frame(height: CGFloat(theme.metrics.editorAdvancedHeight))
            .disabled(busy)
            if let error { ErrorText(text: error) }
        } actions: {
            Button(L("ui-cancel")) { store.sheet = nil }
                .buttonStyle(RokanButtonStyle(kind: .secondary)).disabled(busy)
            Button(L("ui-container-create")) {
                submit($busy, $error) { try store.run(draft, enter: enter) }
            }.buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
                .disabled(busy || (try? preview.get()) == nil)
        }
        .interactiveDismissDisabled(busy)
        .task {
            do { images = try await store.availableImages() }
            catch { if !Task.isCancelled { self.error = error.message } }
        }
        #if canImport(RokanMock)
        .onAppear {
            if store.sampleRun {
                name = "app-web-2"
                ports = [Pair(first: "8081", second: "80")]
                env = [Pair(first: "NODE_ENV", second: "production"), Pair(first: "LOG_LEVEL", second: "info")]
                mounts = [Pair(first: "app_cache", second: "/app/.cache")]
                store.sampleRun = false
            }
        }
        #endif
    }

    private func pairs(_ rows: Binding<[Pair]>, kind: Field, title: String, add: String) -> some View {
        VStack(alignment: .leading, spacing: theme.spacing(1)) {
            Text(title)
            ForEach(rows) { $pair in
                HStack(spacing: theme.spacing(1)) {
                    TextInput(label: title, text: $pair.first, identifier: "\(kind)-from-\(pair.id)", mono: true, showsLabel: false)
                    Text(kind == .env ? "=" : "→")
                    TextInput(label: title, text: $pair.second, identifier: "\(kind)-to-\(pair.id)", mono: true, showsLabel: false)
                    if kind == .mount {
                        Checkbox(isOn: $pair.option, label: L("ui-container-readonly"), identifier: "mount-ro-\(pair.id)")
                    } else if kind == .port {
                        RokanMenu(title: L("ui-transfers-protocol"), indicator: true) {
                            MenuEntry.choice(title: "tcp", checked: !pair.option) { pair.option = false }
                            MenuEntry.choice(title: "udp", checked: pair.option) { pair.option = true }
                        } label: { Text(pair.option ? "udp" : "tcp") }.fixedSize()
                    }
                    IconButton(symbol: .x, label: L("ui-delete"), size: .inline) {
                        rows.wrappedValue.removeAll { $0.id == pair.id }
                    }
                }
            }
            Button { rows.wrappedValue.append(Pair()) } label: { Label(add, icon: .plus) }
                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
        }
    }
}

struct ContainerResourceSheet: View {
    let network: Bool
    @Environment(ContainersStore.self) private var store
    @State private var name = ""
    @State private var driver: String
    @State private var subnet = ""
    @State private var busy = false
    @State private var failure: String?

    init(network: Bool) {
        self.network = network
        _driver = State(initialValue: network ? "bridge" : "local")
    }

    var body: some View {
        FormDialog(title: L(network ? "containers-create-network" : "containers-create-volume"), close: { store.sheet = nil }, width: .medium) {
            Text(L("ui-container-name"))
            TextInput("ui-container-name", text: $name, identifier: "resource-name", mono: true, focusOnAppear: true, showsLabel: false)
            Text(L("ui-container-driver"))
            TextInput("ui-container-driver", text: $driver, identifier: "resource-driver", mono: true, showsLabel: false)
            if network {
                Text(L("ui-container-optional-subnet"))
                TextInput("ui-container-subnet", text: $subnet, identifier: "resource-subnet", mono: true, placeholder: "172.18.0.0/16", showsLabel: false)
            }
            if let failure { ErrorText(text: failure) }
        } actions: {
            Button(L("ui-cancel")) { store.sheet = nil }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-create")) {
                submit($busy, $failure) {
                    if network {
                        try store.createNetwork(name: name, driver: driver, subnet: subnet)
                    } else {
                        try store.createVolume(name: name, driver: driver)
                    }
                }
            }
            .buttonStyle(RokanButtonStyle(kind: .primary)).keyboardShortcut(.defaultAction)
            .disabled(!resourceReady(name: name, driver: driver))
        }
        .disabled(busy).interactiveDismissDisabled(busy)
    }
}
