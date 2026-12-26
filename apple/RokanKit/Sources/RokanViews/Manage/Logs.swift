import RokanCore
import RokanKit
import SwiftUI

private let levels = journalLevels()

struct JournalLine: View {
    let entry: JournalEntry
    var compact = false
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        let priority = entry.priority ?? 7
        HStack(spacing: theme.spacing(1)) {
            Text(journalTime(entry: entry, compact: compact))
            if !compact {
                Text(journalLevel(entry: entry))
                    .foregroundStyle(theme.color(priority < 4 ? .textAlert : priority == 4 ? .statusWarn : .textTertiary))
                    .frame(width: CGFloat(theme.metrics.h32 * 2), alignment: .leading)
                Text(journalOrigin(entry: entry)).frame(width: CGFloat(theme.metrics.h44 * 4), alignment: .leading)
            }
            Text(verbatim: entry.message).foregroundStyle(theme.color(.text)).frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(Font(theme.font(.mono))).lineLimit(1).foregroundStyle(theme.color(.textTertiary))
        .frame(minHeight: CGFloat(theme.metrics.h20)).rokanTooltip(entry.message, when: .truncated).accessibilityElement(children: .combine)
    }
}

private extension LogFile {
    @MainActor var displaySize: String {
        _ = Labels.shared.language
        return fileBytes(n: size)
    }
}

struct ManageLogs: View {
    static func highlighted(_ line: String, keyword: String) -> AttributedString {
        var text = AttributedString(line)
        guard !keyword.isEmpty else { return text }
        var start = text.startIndex
        while let range = text[start...].range(of: keyword, options: .literal) {
            text[range].backgroundColor = Color.yellow
            text[range].foregroundColor = Color.black
            start = range.upperBound
        }
        return text
    }

    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.fileSaver) private var saver
    @State private var filename = ""
    @State private var keyword = ""
    @State private var match = 0
    @State private var earlierLoading = false
    @State private var reachedEnd = false
    private var theme: Theme { settings.theme }
    private var lines: [String] {
        if let matches = store.matches { return matches }
        let text = store.fileText
        if text.isEmpty { return [] }
        return text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
    }

    var body: some View {
        ManageToolbar {
            if store.snapshot.system != .mac {
                NavTabs(panel: true, choices: [
                    Choice(value: false, title: L("ui-manage-journal"), identifier: "manage-journal", help: L("ui-tip-journal")),
                    Choice(value: true, title: L("ui-manage-log-files"), identifier: "manage-files")
                ], selected: store.filesMode) { store.filesMode = $0 }.fixedSize()
            }
        } actions: {
            if store.filesMode { ManageSearch(key: "ui-manage-filter-file", text: $filename) }
            else { download }
        }
        if store.filesMode {
            HStack(spacing: 0) {
                FileList(search: filename).frame(maxWidth: CGFloat(theme.metrics.dockMin * 2))
                theme.color(.separator).frame(width: CGFloat(theme.metrics.separator))
                VStack(spacing: 0) {
                    if let path = store.path {
                        let message = store.files.contains { $0.path == path } ? store.binaryMessage : L("ui-site-log-unlisted")
                        PanelHeader {
                            Text("/var/log/" + path).font(Font(theme.font(.mono))).truncationMode(.middle).rokanTooltip(path, when: .truncated)
                            if let file = store.files.first(where: { $0.path == path }) {
                                let detail = file.displaySize + " · " + logFileModified(file: file, now: store.nowSeconds)
                                Text(detail)
                                    .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                                    .lineLimit(1).rokanTooltip(detail, when: .truncated)
                            }
                            Spacer(minLength: 0)
                            ManageSearch(key: "ui-manage-search-file", text: Binding(get: { keyword }, set: {
                                store.invalidateSearch()
                                keyword = $0
                                match = 0
                            })).disabled(message != nil)
                            if let matches = store.matches, !matches.isEmpty {
                                Text("\(match + 1) / \(matches.count)")
                                IconButton(symbol: .caretUp, label: L("ui-manage-previous"), size: .inline) {
                                    match = (match + matches.count - 1) % matches.count
                                }
                                IconButton(symbol: .caretDown, label: L("ui-manage-next-match"), size: .inline) {
                                    match = (match + 1) % matches.count
                                }
                            }
                            follow.disabled(message != nil && !store.following)
                            download.disabled(message != nil)
                        }
                        if let message {
                            Text(verbatim: message).frame(maxWidth: .infinity, maxHeight: .infinity)
                        } else {
                            console
                        }
                    } else { EmptyPage("ui-search-empty", identifier: "manage-files-empty") }
                }
            }
        } else {
            JournalFilters { follow }
            console
        }
    }

    private var follow: some View {
        Button(L(store.following ? "ui-manage-end-follow" : "ui-manage-follow")) {
            if !store.following && store.filesMode { keyword = "" }
            store.follow(!store.following)
        }.buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact, on: store.following))
            .accessibilityAddTraits(store.following ? .isSelected : [])
    }

    private var download: some View {
        IconButton(symbol: .downloadSimple, label: L("ui-save")) {
            let text = store.filesMode ? lines.joined(separator: "\n") : store.journal.map {
                "\(journalTime(entry: $0, compact: false)) \(journalLevel(entry: $0)) \(journalOrigin(entry: $0)) \($0.message)"
            }.joined(separator: "\n")
            let host = store.snapshot.connection
            Task {
                do { _ = try await saver.save(suggestedName: "rokan.log", text: text) }
                catch { if store.snapshot.connection == host { store.issue = .init(error) } }
            }
        }.disabled(store.filesMode ? store.fileText.isEmpty : store.journal.isEmpty)
    }

    private var console: some View {
        let file = store.filesMode
        let text = file ? lines : []
        let entries = store.journal
        let count = file ? text.count : entries.count
        return ScrollViewReader { proxy in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 0) {
                    if store.earlier && !store.following && store.matches == nil {
                        HStack {
                            Text(file ? L("ui-manage-file-loaded", ["size": bytes(n: UInt64(store.loadedBytes))])
                                      : L("ui-manage-journal-loaded", ["count": String(count)]))
                                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                            Button(L("ui-manage-earlier")) { Task { await earlier() } }
                                .buttonStyle(RokanButtonStyle(kind: .text, size: .compact)).disabled(earlierLoading)
                        }.onAppear { if reachedEnd { Task { await earlier() } } }
                    }
                    ForEach(0..<count, id: \.self) { i in
                        if file {
                            (store.matches == nil ? Text(verbatim: text[i]) : Text(Self.highlighted(text[i], keyword: keyword)))
                                .font(Font(theme.font(.mono))).lineLimit(1).rokanTooltip(text[i], when: .truncated)
                                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h20), alignment: .leading)
                                .background(store.matches != nil && i == match ? theme.color(.selectionRow) : .clear)
                        } else {
                            JournalLine(entry: entries[i])
                        }
                    }
                    Color.clear.frame(height: 1).id("end").onAppear { reachedEnd = true }
                }.padding(.horizontal, theme.spacing(2)).textSelection(.enabled)
            }
            .overlay {
                if count == 0 {
                    EmptyPage(file ? "ui-search-empty" : "ui-manage-journal-empty", identifier: "manage-logs-empty")
                }
            }
            .onChange(of: count, initial: true) { old, new in
                if store.matches != nil { proxy.scrollTo(match) }
                else if store.following || old == 0 || (file && old == 1) { proxy.scrollTo("end", anchor: .bottom) }
                else if new > old && store.matches == nil { proxy.scrollTo(new - old, anchor: .top) }
            }
            .onChange(of: match) { _, index in proxy.scrollTo(index) }
            .onChange(of: store.following) { _, value in if value { proxy.scrollTo("end") } }
            .onChange(of: store.path) { _, _ in keyword = ""; match = 0; reachedEnd = false }
            .onChange(of: store.filter) { _, _ in reachedEnd = false }
            .task(id: keyword) {
                guard file, !store.following, !keyword.isEmpty else { return }
                match = 0
                do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
                guard !Task.isCancelled else { return }
                await store.searchFile(keyword)
            }
        }
    }

    private func earlier() async {
        guard !earlierLoading else { return }
        earlierLoading = true
        if store.filesMode, let path = store.path { await store.wait(store.readFile(path, older: true)) }
        else { await store.wait(store.query(older: true)) }
        earlierLoading = false
    }
}

private struct JournalFilters<Follow: View>: View {
    @ViewBuilder let follow: () -> Follow
    @Environment(ManageStore.self) private var store
    @State private var keyword = ""
    @Environment(SettingsStore.self) private var settings
    @State private var since = Date.now.addingTimeInterval(-3600)
    @State private var until = Date.now

    var body: some View {
        @Bindable var store = store
        let intervals: [JournalInterval] = [.quarterHour, .hour, .today, .custom]
        let titles = [L("ui-manage-quarter-hour"), L("ui-manage-hour"), L("ui-manage-today"), L("ui-manage-custom")]
        PanelHeader {
            RokanMenu(title: L("ui-manage-all-services"), indicator: true) {
                MenuEntry.choice(title: L("ui-manage-all-services"), checked: store.filter.unit == nil) { select(nil) }
                for row in store.services {
                    MenuEntry.choice(title: row.unit + (row.scope == .user ? " · " + L("ui-manage-user-services") : ""),
                                     checked: store.filter.unit == row.unit && store.filter.scope == row.scope) { select(row) }
                }
            } label: { Text(store.filter.unit ?? L("ui-manage-all-services")) }
                .fontWeight(.regular).foregroundStyle(settings.theme.color(.textSecondary)).fixedSize()
            RokanMenu(title: L("ui-manage-all-levels"), indicator: true) {
                MenuEntry.choice(title: L("ui-manage-all-levels"), checked: store.filter.priority == nil) { store.filter.priority = nil; reload() }
                for index in levels.indices {
                    MenuEntry.choice(title: levels[index], checked: store.filter.priority == UInt8(index)) { store.filter.priority = UInt8(index); reload() }
                }
            } label: { Text(store.filter.priority.map { levels[Int($0)] } ?? L("ui-manage-all-levels")) }
                .fontWeight(.regular).foregroundStyle(settings.theme.color(.textSecondary)).fixedSize()
            SegControl(labelID: "ui-manage-since", choices: titles.indices.map {
                Choice(value: intervals[$0], title: titles[$0], identifier: "manage-time-\($0)")
            }, selected: store.interval, size: .compact) { value in
                store.interval = value
                reload()
            }.fixedSize()
            Spacer(minLength: 0)
            ManageSearch(key: "ui-manage-keyword", text: $keyword)
            follow()
        }
        .onAppear {
            keyword = store.filter.keyword ?? ""
            if store.interval == .custom, let start = store.filter.since, let end = store.filter.until {
                since = Date(timeIntervalSince1970: Double(start))
                until = Date(timeIntervalSince1970: Double(end))
            }
        }
        .task(id: keyword) {
            guard keyword != (store.filter.keyword ?? "") else { return }
            do { try await Task.sleep(for: .milliseconds(250)) } catch { return }
            store.filter.keyword = keyword.isEmpty ? nil : keyword
            store.query()
        }
        if store.interval == .custom {
            PanelHeader {
                DatePicker(L("ui-manage-since"), selection: $since, in: ...until)
                DatePicker(L("ui-manage-until"), selection: $until, in: since...)
            }.onChange(of: [since, until]) { _, _ in reload() }
        }
    }

    private func select(_ row: Service?) {
        store.filter.scope = row?.scope ?? .system
        store.filter.unit = row?.unit
        reload()
    }

    private func reload() {
        if store.interval == .custom {
            store.filter.since = UInt64(max(0, since.timeIntervalSince1970))
            store.filter.until = UInt64(max(0, until.timeIntervalSince1970))
        }
        store.query()
    }
}

private struct FileList: View {
    let search: String
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var collapsed = Set<String>()

    var body: some View {
        let theme = settings.theme
        let files = store.files
        let rows = logFilesView(files: files, search: search).map { files[Int($0)] }
        let groups = Dictionary(grouping: rows, by: logFileGroup)
        VStack(spacing: 0) {
            PanelHeader {
                Text(L("ui-manage-name"))
                Spacer()
                Text(L("ui-manage-size"))
                Text(L("ui-manage-modified"))
            }.foregroundStyle(theme.color(.textTertiary))
            ScrollView {
                LazyVStack(spacing: 0) {
                    ForEach(groups.keys.sorted(), id: \.self) { name in
                        let files = groups[name] ?? []
                        PanelShell(title: name, meta: String(files.count), embedded: true, expanded: Binding(
                            get: { !collapsed.contains(name) },
                            set: { if $0 { collapsed.remove(name) } else { collapsed.insert(name) } }
                        ), expansionRows: files.count) {} content: {
                            ForEach(files.indexed, id: \.element.path) { index, row in
                                file(row).modifier(ExpansionRow(index: index))
                            }
                        }
                    }
                }
            }
        }
    }

    private func file(_ file: LogFile) -> some View {
        let theme = settings.theme
        let selected = store.path == file.path
        return Button { store.readFile(file.path) } label: {
            HStack(spacing: theme.spacing(1)) {
                Image(icon: file.readable ? .textAlignLeft : .lock).glyph(CGFloat(theme.metrics.icon)).accessibilityHidden(true)
                Text((file.path as NSString).lastPathComponent).font(Font(theme.font(.mono))).truncationMode(.middle)
                if file.compressed { Mark(text: L("ui-manage-compressed")) }
                if !file.readable { Mark(text: L("ui-manage-no-read")) }
                Spacer(minLength: 0)
                Text(file.displaySize)
                Text(logFileModified(file: file, now: store.nowSeconds)).foregroundStyle(theme.color(.textTertiary))
            }.padding(.horizontal, theme.spacing(2)).frame(height: CGFloat(theme.metrics.h32))
                .lineLimit(1).contentShape(Rectangle())
        }.buttonStyle(.plain).disabled(file.compressed)
            .background(theme.color(selected ? .selectionRow : .background))
            .accessibilityAddTraits(selected ? .isSelected : [])
            .rokanTooltip(file.compressed ? L("ui-manage-compressed-hint") : file.path)
    }
}
