import RokanCore
import RokanKit
import SwiftUI

struct PluginTaskBanner: View {
    let task: PluginRunView
    let page: Bool
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    private var theme: Theme { settings.theme }

    var body: some View {
        let running = task.tone == .running
        let failed = task.tone == .failed
        PanelBanner(title: task.title, detail: task.detail, symbol: running ? nil : failed ? .warning : .check,
                    alert: failed, progress: running, buttons: buttons, dismiss: dismiss)
        if let raw = task.raw {
            PanelOutput(text: raw).padding(.horizontal, theme.spacing(2))
        }
    }

    private var dismiss: (@MainActor () -> Void)? {
        guard task.dismissable, let run = task.run else { return nil }
        return { store.dismissPluginTask(run: run) }
    }

    var buttons: [BannerButton] {
        var buttons = task.buttons.map { button in
            BannerButton(title: button.title, enabled: button.blocked == nil,
                         help: button.blocked, identifier: "plugin-task-\(button.command)") {
                if button.command == .cancel, let run = task.run { store.cancelPluginRun(run) }
                else { store.runPlugin(task.id, button.command) }
            }
        }
        if page && task.hasOutput {
            buttons.append(BannerButton(title: store.plugins.showsOutput ? L("plugin-view-output-hide") : L("ui-site-output"),
                                        identifier: "plugin-toggle-output") { store.plugins.showsOutput.toggle() })
        }
        return buttons
    }
}

struct PluginTaskOutput: View {
    let task: PluginRunView
    @Environment(ManageStore.self) private var store
    @Environment(SettingsStore.self) private var settings
    @Environment(\.pasteboard) private var pasteboard

    var body: some View {
        let theme = settings.theme
        HStack(alignment: .top, spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: theme.spacing(2)) {
                    Text(verbatim: task.stepsTitle).groupLabel(theme).accessibilityAddTraits(.isHeader)
                    StepList(steps: task.steps, now: store.now)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, theme.spacing(2)).padding(.vertical, theme.spacing(3))
                .overlayScrollers()
            }
            .frame(width: 7 * theme.spacing(6))
            theme.color(.hairline).frame(width: CGFloat(theme.metrics.separator))
            VStack(spacing: 0) {
                PanelHeader {
                    Text(L("plugin-view-output")).groupLabel(theme).accessibilityAddTraits(.isHeader)
                    Spacer(minLength: 0)
                    Button { pasteboard.copy(store.plugins.output.text) } label: { Label(L("ui-site-copy"), icon: .copy) }
                        .buttonStyle(RokanButtonStyle(kind: .text, size: .compact))
                        .disabled(!task.hasOutput)
                        .accessibilityIdentifier("plugin-copy-output")
                }
                LiveOutput(output: store.plugins.output, label: L("plugin-view-output"), theme: theme)
                    .background(theme.color(.terminal))
            }
        }
    }
}
