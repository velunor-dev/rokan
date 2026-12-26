import RokanCore
import RokanKit
import SwiftUI

struct ContainerConsole: View {
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dockControls) private var dockControls
    @State private var compose = ""

    var body: some View {
        let theme = settings.theme
        let details = store.snapshot.details
        let issue = store.snapshot.composeIssue
        let project = issue == nil ? store.selected?.project : nil
        let choices: [Choice<RokanCore.ContainerConsole>] = [
            Choice(value: .logs, title: L("ui-container-logs"), identifier: "container-logs"),
            Choice(value: .environment, title: L("ui-container-env"), identifier: "container-env", detail: details.map { String($0.envKeys.count) }),
            Choice(value: .mounts, title: L("ui-container-mounts"), identifier: "container-mounts", detail: details.map { String($0.mounts.count) }),
            Choice(value: .compose, title: L("ui-container-compose"), identifier: "container-compose", enabled: project != nil, help: issue),
        ]
        let heading = HStack(spacing: theme.spacing(2)) {
            NavTabs(panel: true, choices: choices, selected: store.console) { store.console = $0 }
            Text(store.selected?.name ?? "").lineLimit(1).foregroundStyle(theme.color(.textSecondary))
                .rokanTooltip(store.selected?.name ?? "", when: .truncated)
        }
        VStack(spacing: 0) {
            if store.console != .logs {
                PanelHeader {
                    heading
                    Spacer(minLength: 0)
                    dockControls
                }.dockMoves()
            }
            switch store.console {
            case .logs: ContainerLogs(heading: heading)
            case .environment:
                ScrollView {
                    LazyVStack(spacing: 0) {
                        ForEach(details?.envKeys ?? [], id: \.self) { key in
                            let value = store.revealed[key]
                            HStack(spacing: theme.spacing(2)) {
                                Text(key).frame(maxWidth: .infinity, alignment: .leading)
                                Text(value ?? "••••••••").textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                                IconButton(symbol: value == nil ? .eye : .eyeSlash,
                                           label: L(value == nil ? "ui-container-reveal" : "ui-container-hide") + " " + key) {
                                    store.toggleEnv(key)
                                }
                            }.padding(.horizontal, theme.spacing(2)).font(Font(theme.font(.mono)))
                        }
                    }
                }.onDisappear { store.hideEnv() }
            case .mounts:
                ScrollView { ContainerMounts(mounts: details?.mounts ?? []) }
            case .compose:
                ScrollView([.horizontal, .vertical]) {
                    Text(compose).font(Font(theme.font(.mono))).textSelection(.enabled).padding(theme.spacing(2))
                }
                .task(id: project) {
                    compose = ""
                    guard let project else { return }
                    let result: String
                    do { result = try await store.composeFile(project) }
                    catch { result = error.message }
                    if !Task.isCancelled { compose = result }
                }
                .onDisappear { compose = "" }
            }
        }
    }
}

enum ContainerDisplay {
    static func logTime(_ before: Substring) -> Substring? {
        var rest = before
        for i in 0..<8 {
            guard let character = rest.popFirst(), (i == 2 || i == 5) ? character == ":" : character.isNumber else { return nil }
        }
        guard !rest.isEmpty, rest.allSatisfy(\.isWhitespace) else { return nil }
        return before[..<rest.startIndex]
    }
}

private struct ContainerLogs<Heading: View>: View {
    let heading: Heading
    @Environment(\.dockControls) private var dockControls
    @Environment(ContainersStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.fileSaver) private var saver
    @State private var query = ""
    @State private var level: LogLevel?
    private var theme: Theme { settings.theme }
    private let levels: [LogLevel] = [.info, .warn, .error, .debug, .other]

    var body: some View {
        let logs = store.logs
        let lines = level == nil && query.isEmpty ? logs.lines : logs.lines.filter { (level == nil || level == $0.level) && (query.isEmpty || textMatches(haystack: $0.text, query: query)) }
        let tools = HStack(spacing: theme.spacing(2)) {
            TextInput("ui-container-search-logs", text: $query, identifier: "container-log-search", placeholder: L("ui-container-search-logs"), icon: .magnifyingGlass, showsLabel: false)
                .frame(width: CGFloat(theme.metrics.h40 * 4))
            RokanMenu(title: L("ui-container-levels"), indicator: true) {
                MenuEntry.choice(title: L("ui-container-levels"), checked: level == nil) { level = nil }
                for choice in levels {
                    MenuEntry.choice(title: String(describing: choice).uppercased(), checked: level == choice) { level = choice }
                }
            } label: { Text(level.map { String(describing: $0).uppercased() } ?? L("ui-container-levels")) }
                .fixedSize()
            Spacer(minLength: 0)
            Button(L("ui-container-follow")) { store.follow(!logs.following) }
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact, on: logs.following))
                .accessibilityAddTraits(logs.following ? .isSelected : [])
            IconButton(symbol: .downloadSimple, label: L("ui-save")) {
                let version = store.snapshot.disclosureVersion
                let text = lines.map(\.text).joined(separator: "\n")
                Task {
                    do { _ = try await saver.save(suggestedName: "docker.log", text: text) }
                    catch { store.setError(error.localizedDescription, version: version) }
                }
            }.disabled(lines.isEmpty)
        }
        VStack(spacing: 0) {
            ViewThatFits(in: .horizontal) {
                PanelHeader(height: CGFloat(theme.metrics.h40)) {
                    heading.fixedSize()
                    Spacer(minLength: 0)
                    tools.fixedSize()
                    dockControls
                }.dockMoves()
                VStack(spacing: 0) {
                    PanelHeader {
                        heading
                        Spacer(minLength: 0)
                        dockControls
                    }.dockMoves()
                    PanelHeader(height: CGFloat(theme.metrics.h40)) { tools }
                }
            }
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(lines.indices, id: \.self) { index in
                            let line = lines[index]
                            logLine(line)
                                .lineLimit(1).truncationMode(.tail)
                                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h20), alignment: .leading)
                                .rokanTooltip(line.text, when: .truncated)
                        }
                        if let ended = logs.ended { Text(ended).foregroundStyle(theme.color(.textSecondary)) }
                        Color.clear.frame(height: 1).id("end")
                    }
                    .padding(.horizontal, theme.spacing(2)).font(Font(theme.font(.mono))).textSelection(.enabled)
                }
                .background(theme.color(.terminal))
                .onChange(of: logs.next, initial: true) { _, _ in
                    if logs.following { proxy.scrollTo("end", anchor: .bottomLeading) }
                }
                .onChange(of: logs.following) { _, follow in
                    if follow { proxy.scrollTo("end", anchor: .bottomLeading) }
                }
            }
        }
        .onAppear { store.setLogging(true) }
        .task(id: window.visible) {
            guard window.visible else { return }
            while !Task.isCancelled {
                store.readLogs()
                try? await Task.sleep(for: .milliseconds(100))
            }
        }
        .onDisappear { store.setLogging(false) }
    }

    @ViewBuilder private func logLine(_ line: LogLine) -> some View {
        let range = NSRange(location: Int(line.levelStart), length: Int(line.levelLength))
        if line.levelLength > 0, let word = Range(range, in: line.text) {
            let before = line.text[..<word.lowerBound]
            let after = line.text[word.upperBound...]
            let level = Text(line.text[word]).foregroundColor(theme.color(color(line.tone)))
            if let time = ContainerDisplay.logTime(before), after.first?.isWhitespace == true {
                HStack(spacing: theme.spacing(2)) {
                    Text(time).foregroundStyle(theme.color(.textSecondary))
                    level.frame(width: CGFloat(theme.metrics.h56), alignment: .leading)
                    Text(after.drop(while: \.isWhitespace)).foregroundStyle(theme.color(.text))
                }
            } else {
                (Text(before) + level + Text(after)).foregroundStyle(theme.color(.text))
            }
        } else {
            Text(verbatim: line.text).foregroundStyle(theme.color(color(line.tone)))
        }
    }

    private func color(_ level: LogTone) -> ThemeColorName {
        switch level {
        case .alert: .textAlert
        case .warning: .statusWarn
        case .muted: .textTertiary
        case .normal: .text
        }
    }
}
