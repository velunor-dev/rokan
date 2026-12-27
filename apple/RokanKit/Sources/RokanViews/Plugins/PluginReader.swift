// The files of a package, for the dialogs of the plugins page and of the management page. Each brings its own way to read
// them. Nothing is shown once the dialog they belong to is gone, also while its sheet leaves.
import RokanCore
import RokanKit
import SwiftUI

extension PluginFileRow: Identifiable { public var id: UInt32 { index } }

struct PluginReader: View {
    let files: PluginFiles
    let initial: UInt32?
    let shown: @MainActor () -> Bool
    let load: @MainActor (UInt32) async -> String
    let back: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @Environment(WindowState.self) private var window
    @Environment(\.pasteboard) private var pasteboard
    @State private var selection: UInt32?
    @State private var text: String?
    @FocusState private var focused: UInt32?
    private var theme: Theme { settings.theme }

    var body: some View {
        if shown() {
            let index = selection ?? initial
            let label = files.files.first { $0.index == index }?.path ?? files.title
            let room = min(window.size.height - 4 * theme.spacing(4), 15 * CGFloat(theme.metrics.h48))
            FormDialog(title: files.title, close: back, width: .reader, maxWidth: window.size.width) {
                HStack(spacing: 0) {
                    sidebar(index)
                    theme.color(.hairline).frame(width: CGFloat(theme.metrics.separator))
                    NumberedText(text: .constant(text ?? ""), editable: false, label: label, theme: theme)
                        .id(index)
                }
                .frame(height: max(CGFloat(theme.metrics.h32), room - CGFloat(theme.metrics.h56 + theme.metrics.editorFooterHeight)))
                .padding(.horizontal, -theme.spacing(4)).padding(.vertical, -theme.spacing(3))
            } actions: {
                Text(verbatim: files.footer).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                Spacer(minLength: 0)
                Button { if let text { pasteboard.copy(text) } } label: { Label(L("ui-terminal-copy"), icon: .copy) }
                    .buttonStyle(RokanButtonStyle(kind: .text)).disabled(text == nil)
                Button(L("ui-lock-back"), action: back).buttonStyle(RokanButtonStyle(kind: .primary))
                    .keyboardShortcut(.defaultAction).accessibilityIdentifier("plugin-reader-back")
            }
            .onAppear { focused = index }
            .task(id: index) {
                guard let index else { return }
                let content = await load(index)
                if !Task.isCancelled && shown() { text = content }
            }
        }
    }

    private func select(_ index: UInt32) {
        if index != (selection ?? initial) { text = nil }
        selection = index
        focused = index
    }

    private func sidebar(_ index: UInt32?) -> some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(spacing: 0) {
                    ForEach(files.files) { file in
                        Button { select(file.index) } label: {
                            ListRow(text: file.path, meta: file.size, compactMeta: true, mono: true)
                        }
                        .buttonStyle(.plain).focusable().focused($focused, equals: file.index)
                        .background(index == file.index ? theme.color(.selectionNav) : .clear,
                                    in: RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius)))
                        .accessibilityAddTraits(index == file.index ? .isSelected : [])
                    }
                }
                .padding(theme.spacing(1))
                .overlayScrollers(fade: .panelRaised)
            }
            .frame(width: 5 * CGFloat(theme.metrics.h40))
            .onChange(of: index, initial: true) { if let index { proxy.scrollTo(index) } }
            .onMoveCommand { direction in
                if let index, let next = files.files.map(\.index).neighbour(of: index, moving: direction, vertical: true) { select(next) }
            }
        }
    }
}
