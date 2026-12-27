// The Rokan icon steps aside only while a pinned host really has an icon, so the menu bar always keeps a way in.
// A click can precede the bridge's lock notification. Re-read Rust at the point of disclosure
// and at dispatch. The panel is hosted on its own, so it applies the Reduce Motion setting itself (MotionSetting). A completed start may outlive Stop and a later start of the same forward.
import Observation
import RokanCore
import RokanKit
import SwiftUI

@MainActor public final class StatusController {
    private let host: any StatusHost
    private let model: AppModel
    private let tray: TrayStore
    private let forwards: ForwardsStore
    private let pins: PinsStore
    private let actions: TrayActions
    private var starts: [String: UUID] = [:]

    public var beforeOpen: (() -> Void)?
    public var trayStarts: Set<String> { Set(starts.keys) }

    public init(host: any StatusHost, model: AppModel, stores: Stores, actions: TrayActions) {
        self.host = host
        self.model = model
        self.tray = stores.tray
        self.forwards = stores.forwards
        self.pins = stores.pins
        self.actions = actions
        host.clicked = { [weak self] in self?.toggle() }
        model.onLock { [weak self] in
            self?.dismiss()
            self?.refresh()
        }
        observe()
    }

    public func dismiss() { host.dismiss() }

    private func observe() {
        withObservationTracking {
            _ = model.lock.locked
            refresh()
        } onChange: { [weak self] in
            Task { @MainActor in self?.observe() }
        }
    }

    private func refresh() {
        let icon = tray.snapshot.icon
        let label = switch icon {
        case .normal: L("ui-tray-label")
        case .attention: L("ui-tray-label-attention")
        case .locked: L("ui-tray-label-locked")
        }
        host.show(image: TrayIconImage.image(for: icon), label: label, title: nil, toolTip: nil, length: NSStatusItem.squareLength)
        host.isVisible = !pins.snapshot.hideDefault || pins.snapshot.shown(locked: model.lockedNow).isEmpty
    }

    private func toggle() {
        guard !host.isPresented else { dismiss(); return }
        beforeOpen?()
        let locked = model.lockedNow
        tray.refresh()
        let panel = TrayContainer(tray: tray, model: model, lockedOnOpen: locked, forwards: forwards,
                                  busyQuitting: actions.busyQuitting, perform: { [weak self] in self?.perform($0) })
        host.present(TrayHostingView(panel: panel, model: model))
    }

    private func perform(_ command: TrayCommand) {
        let locked = model.lockedNow
        if locked {
            switch command {
            case .raise(nil), .quit: break
            default: dismiss(); return
            }
        }
        guard !actions.busyQuitting() else {
            if case .mcp(_, let finish) = command { finish(nil) }
            return
        }
        switch command {
        case .focus(let id):
            dismiss()
            actions.focus(id)
            actions.raise(.terminal)
        case .raise(let page):
            dismiss()
            actions.raise(page)
        case .mcp(let enabled, let finish):
            Task {
                guard !model.lockedNow, !actions.busyQuitting() else { return finish(nil) }
                finish(await model.ai.configureMcp(enabled, port: model.ai.servers.mcpPort))
            }
        case .lock:
            guard model.lock.password else { return }
            dismiss()
            actions.lock()
        case .quit:
            dismiss()
            actions.quit()
        case .forward(let id, .stop):
            starts[id] = nil
            actions.stopForward(id)
        case .forward(let id, .start):
            guard starts[id] == nil else { return }
            let token = UUID()
            starts[id] = token
            forwards.switchForward(id, on: true) { [self] in
                guard starts[id] == token else { return }
                if !model.lockedNow && !actions.busyQuitting() { await actions.startForward(id) }
                if starts[id] == token { starts[id] = nil }
            }
        }
    }
}

private struct TrayContainer: View {
    let tray: TrayStore
    let model: AppModel
    let lockedOnOpen: Bool
    let forwards: ForwardsStore
    let busyQuitting: () -> Bool
    let perform: (TrayCommand) -> Void

    var body: some View {
        var state = tray.snapshot
        if lockedOnOpen || model.lockedNow { state.icon = .locked }
        return TrayPanel(snapshot: state, password: model.lock.password, ai: model.ai, theme: model.settings.theme,
                         busy: busyQuitting(), pendingSwitches: forwards.pendingSwitches, address: forwards.address, perform: perform)
    }
}
