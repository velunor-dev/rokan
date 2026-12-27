// The dialogs of the plugins of one host. Those of installing and updating belong to the plugins page.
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
            case .uninstall(let confirm):
                PluginUninstall(confirm: confirm)
            case .files(let files):
                PluginReader(files: files, initial: files.files.first?.index, shown: { store.plugins.dialog?.id == ticket },
                             load: { await store.pluginFile(ticket: ticket, index: $0) }) { store.closePluginDialog(dialog) }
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
