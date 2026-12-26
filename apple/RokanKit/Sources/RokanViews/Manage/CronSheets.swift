import RokanCore
import RokanKit
import SwiftUI

struct CronEditorSheet: View {
    let editor: ManageStore.Editor
    @Environment(HostsStore.self) private var hosts
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var schedule: CronSchedule
    private var expression: String { cronExpression(schedule: schedule) }
    @State private var validated: String?
    @State private var runs: [UInt64] = []
    @State private var validationError: String?
    @State private var command: String
    @State private var comment: String
    @State private var user: String
    private var file: Bool { if case .file = editor.table.source { true } else { false } }

    init(editor: ManageStore.Editor) {
        self.editor = editor
        _schedule = State(initialValue: editor.entry?.schedule ?? parseCron(expression: "0 0 * * *"))
        _command = State(initialValue: editor.entry?.command ?? "")
        _comment = State(initialValue: editor.entry?.comment ?? "")
        _user = State(initialValue: editor.entry?.user ?? "")
    }

    var body: some View {
        let theme = settings.theme
        let check = checkCronDraft(command: command, comment: comment, user: file ? user : nil)
        let valid = validated == expression
        let saving = store.refused(.cron(source: editor.table.source))
        FormDialog(title: L(editor.entry == nil ? "ui-manage-new" : "ui-manage-edit"), close: { store.close(editor) }, width: .medium) {
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(3)) {
                    let account = hosts.hosts.row(id: store.snapshot.connection)?.user ?? ""
                    KeyValueLine(title: L("ui-manage-source"), value: cronSourceDescription(source: editor.table.source, account: account), identifier: "cron-source")
                    if file { TextInput("ui-manage-user", text: $user, identifier: "cron-user") }
                    ScheduleFields(schedule: $schedule, error: validationError)
                    CronRuns(dates: valid ? runs : [])
                        .task(id: expression) { await preview(expression) }
                        .padding(theme.spacing(2)).background(theme.color(.field))
                    TextInput("ui-manage-command", text: $command, identifier: "cron-command", mono: true,
                              error: check.newline ? L("manage-field-newline") : nil)
                    TextInput("ui-manage-comment", text: $comment, identifier: "cron-comment")
                    Text(L("ui-manage-comment-hint"))
                    ManageErrorBar()
                }.padding(theme.spacing(1))
            }.frame(maxHeight: CGFloat(theme.metrics.h44 * 11)).fixedSize(horizontal: false, vertical: true)
                .font(Font(theme.font(.small))).foregroundStyle(theme.color(.textSecondary))
        } actions: {
            Text(L("ui-manage-save-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button(L("ui-cancel")) { store.close(editor) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
            Button(L("ui-save")) {
                let change = CronEdit.upsert(line: editor.entry?.line, expression: expression, command: command,
                                             comment: comment, user: file ? user : nil)
                store.save(editor, change)
            }.keyboardShortcut(.defaultAction).buttonStyle(RokanButtonStyle(kind: .primary))
                .disabled(!valid || check.invalidUser || check.newline || check.blank)
        }.dropdownHost().disabled(saving).interactiveDismissDisabled(saving)
    }

    private func preview(_ value: String) async {
        validated = nil
        validationError = nil
        guard !value.isEmpty else {
            if schedule.frequency == .weekly { validationError = L("ui-manage-expression-error") }
            return
        }
        if let entry = editor.entry, entry.expression == value, entry.state == .enabled {
            runs = entry.nextRuns
            validated = value
            return
        }
        do {
            try await Task.sleep(for: .milliseconds(300))
            let next = try await store.preview(value, editor: editor)
            guard expression == value else { return }
            runs = next
            validated = value
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled, expression == value else { return }
            validationError = ManageStore.Issue(error).message
        }
    }
}

private struct ScheduleFields: View {
    @Binding var schedule: CronSchedule
    let error: String?
    @Environment(SettingsStore.self) private var settings
    private let frequencies: [(CronFrequency, String)] = [
        (.minutes, "ui-manage-minutes"), (.hours, "ui-manage-hours"), (.daily, "ui-manage-daily"),
        (.weekly, "ui-manage-weekly"), (.monthly, "ui-manage-monthly"), (.yearly, "ui-manage-yearly"),
        (.reboot, "manage-reboot"), (.custom, "ui-manage-custom-frequency")
    ]

    var body: some View {
        let theme = settings.theme
        HStack(spacing: theme.spacing(2)) {
            Text(L("ui-manage-frequency"))
            Dropdown(titleID: "ui-manage-frequency", identifier: "cron-frequency",
                     choices: frequencies.map { Choice(value: $1, title: L($1), identifier: $1) },
                     selected: frequencies.first { $0.0 == schedule.frequency }!.1) { id in
                guard let (frequency, _) = frequencies.first(where: { $0.1 == id }) else { return }
                schedule = switchFrequency(schedule: schedule, frequency: frequency)
            }
            switch schedule.frequency {
            case .minutes:
                interval($schedule.every, 1...59, unit: "ui-manage-unit-minutes")
            case .hours:
                interval($schedule.every, 1...23, unit: "ui-manage-unit-hours")
                number("ui-manage-minute", $schedule.minute, 0...59)
            case .daily, .weekly, .monthly:
                if schedule.frequency == .monthly { number("ui-manage-day", $schedule.day, 1...31) }
                HStack(spacing: theme.spacing(0)) {
                    number("ui-manage-time", $schedule.hour, 0...23, padded: true)
                    Text(":")
                    number("ui-manage-minute", $schedule.minute, 0...59, padded: true).labelsHidden()
                }
            case .yearly, .reboot, .custom: EmptyView()
            }
        }
        if schedule.frequency == .weekly {
            let names = ["manage-sun", "manage-mon", "manage-tue", "manage-wed", "manage-thu", "manage-fri", "manage-sat"]
            HStack(spacing: theme.spacing(1)) {
                Text(L("ui-manage-weekdays"))
                ForEach([1, 2, 3, 4, 5, 6, 0] as [UInt32], id: \.self) { day in
                    let key = names[Int(day)]
                    TabChoice(choice: Choice(value: day, title: L(key), identifier: key),
                              selected: schedule.weekdays.contains(day)) {
                        if schedule.weekdays.contains(day) {
                            schedule.weekdays.removeAll { $0 == day }
                        } else {
                            schedule.weekdays.append(day)
                            schedule.weekdays.sort()
                        }
                    }
                }
            }
        }
        if schedule.frequency == .custom {
            TextInput("ui-manage-expression", text: $schedule.original, identifier: "cron-expression", mono: true,
                      error: error, focusOnAppear: true)
            Text(L("ui-manage-expression-hint"))
        } else if let error {
            ErrorText(text: error)
        }
    }

    private func interval(_ value: Binding<UInt8>, _ range: ClosedRange<UInt8>, unit: String) -> some View {
        HStack(spacing: settings.theme.spacing(1)) {
            Text(L("ui-manage-every")).accessibilityHidden(true)
            number(unit, value, range).labelsHidden()
            Text(L(unit)).accessibilityHidden(true)
        }
    }

    private func number(_ key: String, _ value: Binding<UInt8>, _ range: ClosedRange<UInt8>, padded: Bool = false) -> some View {
        Dropdown(titleID: key, identifier: "cron-\(key)", choices: range.map { number in
            Choice(value: String(number), title: padded ? String(format: "%02d", number) : String(number),
                   identifier: "cron-\(key)-\(number)")
        }, selected: String(value.wrappedValue)) { if let number = UInt8($0) { value.wrappedValue = number } }
        .fixedSize()
    }
}

struct RestoreRow<Content: View>: View {
    let title: String
    let restore: () -> Void
    @ViewBuilder let content: () -> Content
    @State private var hovered = false
    @FocusState private var focused: Bool

    var body: some View {
        HStack {
            content()
            Button(title, action: restore)
                .buttonStyle(RokanButtonStyle(kind: .secondary, size: .compact))
                .focused($focused).rowActions(hovered || focused)
        }
        .contentShape(Rectangle()).onHover { hovered = $0 }
        .rokanContextMenu(title) { MenuEntry(title: title, icon: .clockCounterClockwise, identifier: "history-restore") { restore() } }
    }
}

struct CronBackups: View {
    let history: ManageStore.History
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @State private var selected: CronBackup?

    var body: some View {
        let theme = settings.theme
        let saving = store.refused(.cron(source: history.source))
        FormDialog(title: L("ui-manage-backups") + " · " + history.source.title, close: { store.close(history) }, width: .large) {
            PanelHeader {
                Text(L("ui-manage-backup-time"))
                Spacer()
                Text(L("ui-manage-changes"))
                Spacer()
            }
            if history.items.isEmpty { Text(L("ui-manage-no-backups")) }
            ForEach(history.items, id: \.id) { backup in
                RestoreRow(title: L("manage-rollback"), restore: { selected = backup }) {
                    Text(manageTime(stamp: backup.time))
                    Spacer()
                    Text("+\(backup.added)").foregroundStyle(theme.color(.statusOk))
                    Text("-\(backup.removed)").foregroundStyle(theme.color(.textAlert))
                    Spacer()
                }.font(Font(theme.font(.mono))).frame(height: CGFloat(theme.metrics.h32))
                    .accessibilityElement(children: .contain).accessibilityIdentifier("cron-backup-\(backup.id)")
            }
            ManageErrorBar()
        } actions: {
            Text(L("ui-manage-backup-note")).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
            Spacer()
            Button(L("ui-close")) { store.close(history) }
                .buttonStyle(RokanButtonStyle(kind: .secondary))
        }
        .dropdownHost().disabled(saving).interactiveDismissDisabled(saving)
        .sheet(isPresented: Binding(get: { selected != nil }, set: { if !$0 { selected = nil } })) {
            if let backup = selected {
                ConfirmDialog(title: L("ui-manage-rollback-title", ["time": manageTime(stamp: backup.time)]),
                              description: L("ui-manage-backup-note"), action: L("ui-manage-restore"), danger: true,
                              cancel: { selected = nil }, confirm: {
                                  selected = nil
                                  store.rollback(history, backup)
                              })
            }
        }
    }
}
