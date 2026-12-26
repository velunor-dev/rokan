// A target is one specific connection generation and epoch. Never opt a newly opened or reconnected terminal in.
import RokanCore
import RokanKit
import SwiftUI

struct SyncInputSheet: View {
    @Environment(SessionsStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.dismiss) private var dismiss
    @State private var targets: [String: SyncTarget] = [:]
    @State private var stale = false

    static func initial(_ snapshot: SessionsSnapshot) -> [String: SyncTarget] {
        Dictionary(uniqueKeysWithValues: snapshot.syncChoices.filter(\.chosen).map { ($0.session, $0.target) })
    }

    var body: some View {
        let theme = settings.theme
        let choices = store.snapshot.syncChoices
        let row = CGFloat(theme.metrics.h36)
        let sections = Set(choices.map(\.local)).count
        let height = row * CGFloat(choices.count) + CGFloat(theme.metrics.h32) * CGFloat(sections)
        VStack(alignment: .leading, spacing: theme.spacing(2)) {
            Text(labelCount(id: "ui-sync-title", n: UInt32(targets.count)))
                .font(Font(theme.font(.dialogTitle))).foregroundStyle(theme.color(.textEmphasis))
            Text(L("ui-sync-input-help"))
            ScrollView { groups(choices).overlayScrollers() }
                .frame(height: min(height, row * 10))
            if stale { ErrorText(text: L("ui-sync-stale")) }
            HStack(spacing: theme.spacing(5)) {
                Spacer()
                Button(L("ui-cancel"), role: .cancel) { dismiss() }
                    .buttonStyle(RokanButtonStyle(kind: .secondary)).keyboardShortcut(.defaultAction)
                Button(L(store.snapshot.syncInput ? "ui-save" : "ui-sync-start")) {
                    if store.setSyncTargets(targets) { dismiss() } else { stale = true }
                }
                .buttonStyle(RokanButtonStyle(kind: .danger))
                .disabled(targets.isEmpty)
                .accessibilityIdentifier("sync-start")
            }
        }
        .font(Font(theme.font(.body)))
        .foregroundStyle(theme.color(.textSecondary))
        .padding(theme.spacing(4))
        .frame(width: theme.spacing(6) * 16)
        .floating()
        .cancelsOnEscape { dismiss() }
        .onAppear { targets = Self.initial(store.snapshot) }
        .onChange(of: choices.map(\.target)) {
            targets = targets.filter { id, target in choices.contains { $0.session == id && $0.target == target } }
        }
    }

    private func groups(_ choices: [SyncChoice]) -> some View {
        VStack(spacing: 0) {
            group("ui-sync-remote", choices.filter { !$0.local })
            group("ui-sync-local", choices.filter(\.local))
        }
    }

    @ViewBuilder private func group(_ title: String, _ choices: [SyncChoice]) -> some View {
        let theme = settings.theme
        if !choices.isEmpty {
            let count = choices.filter { targets[$0.session] == $0.target }.count
            Checkbox(isOn: Binding {
                count == choices.count
            } set: { on in
                for choice in choices { targets[choice.session] = on ? choice.target : nil }
            }, label: "\(L(title))  \(choices.count)", identifier: title, mixed: count > 0 && count < choices.count)
                .frame(maxWidth: .infinity, minHeight: CGFloat(theme.metrics.h32), alignment: .leading)
            ForEach(choices, id: \.session) { choice in
                Toggle(isOn: Binding {
                    targets[choice.session] == choice.target
                } set: { targets[choice.session] = $0 ? choice.target : nil }) {
                    Dot(style: .session(choice.dot))
                    Text(choice.name).truncationMode(.middle).layoutPriority(1).rokanTooltip(choice.name, when: .truncated).foregroundStyle(theme.color(.text))
                    Spacer()
                    Text(choice.detail).rokanTooltip(choice.detail, when: .truncated).font(Font(theme.font(.mono))).foregroundStyle(theme.color(.textTertiary))
                }
                .toggleStyle(RokanCheckbox())
                .accessibilityLabel(choice.name + ", " + choice.detail)
                .lineLimit(1)
                .padding(.leading, theme.spacing(4))
                .frame(height: CGFloat(theme.metrics.h36))
                .accessibilityIdentifier("sync-\(choice.session)")
            }
        }
    }
}
