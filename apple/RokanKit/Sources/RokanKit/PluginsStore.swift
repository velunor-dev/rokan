// The core words and decides everything on the plugins page and in its dialogs. Its dialogs stand over whichever page asked
// for them. Closing one never stops the work it started.
import AppKit
import Observation
import RokanCore
import UniformTypeIdentifiers

@MainActor @Observable public final class PluginsStore: SnapshotStore<PluginsView>, SnapshotModel {
    public private(set) var dialog: PluginsDialog?
    private let plugins: any PluginsProtocol

    public init(plugins: any PluginsProtocol, bridge: Bridge) {
        self.plugins = plugins
        dialog = plugins.dialog()
        super.init(bridge, .plugins, read: plugins.view)
    }

    override func updateSnapshot() {
        super.updateSnapshot()
        let next = plugins.dialog()
        if next != dialog { dialog = next }
    }

    public func update(_ change: (any PluginsProtocol) -> Void) {
        change(plugins)
        refresh()
    }

    public func pickFile(_ picker: any FilePicker) async {
        if let path = await picker.pick(directory: false, types: [.gzip], showHidden: false) {
            update { $0.openFile(path: path) }
        }
    }

    public func file(ticket: UInt64, index: UInt32) async -> String {
        await pluginText { [plugins] in plugins.file(ticket: ticket, index: index, offset: $0, limit: $1) }
    }
}

extension PluginsDialog: Identifiable {
    public var id: UInt64 {
        switch self {
        case .install(let install): install.confirm.ticket
        case .files(let files): files.ticket
        case .remove(let ticket, _, _, _), .refused(let ticket, _, _, _): ticket
        }
    }
}

@MainActor public enum PluginIcons {
    private static var images: [String: NSImage] = [:]

    public static func image(_ svg: String?) -> NSImage? {
        guard let svg else { return nil }
        if let image = images[svg] { return image }
        let image = NSImage(data: Data(svg.utf8))
        image?.isTemplate = true
        images[svg] = image
        return image
    }
}

func pluginText(_ read: @escaping @Sendable (_ offset: UInt64, _ limit: UInt32) -> OutputBlock) async -> String {
    let work = Task.detached {
        var data = Data()
        var offset: UInt64 = 0
        while !Task.isCancelled {
            let block = read(offset, 65536)
            if block.bytes.isEmpty { return String(decoding: data, as: UTF8.self) }
            data.append(block.bytes)
            offset = block.next
        }
        return ""
    }
    return await withTaskCancellationHandler { await work.value } onCancel: { work.cancel() }
}
