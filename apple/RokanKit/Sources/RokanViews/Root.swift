// Main window screen selection. Unmount the shell entirely during lock and pending restore. Present RestoreFlow
// above the screen switch because it can start before the shell exists. Apply MotionSetting to the whole hierarchy
// including sheets, and separately to independently hosted panels. The same goes for focusRings.
import func RokanCore.effectiveMotion
import RokanKit
import SwiftUI

public struct Root: View {
    @Environment(\.fileSaver) private var saver
    @State private var security: SecurityModel?
    private let model: AppModel
    private let registry: ShortcutRegistry
    private let stores: Stores
    private let samples: [Panel]
    private let quit: @MainActor () -> Void
    private let confirm: @MainActor (String) async -> Bool

    public init(
        model: AppModel, registry: ShortcutRegistry, stores: Stores, samples: [Panel] = [], quit: @escaping @MainActor () -> Void,
        confirm: @escaping @MainActor (String) async -> Bool
    ) {
        self.model = model
        self.registry = registry
        self.stores = stores
        self.samples = samples
        self.quit = quit
        self.confirm = confirm
    }

    public var body: some View {
        Group {
            switch model.screen {
            case .starting: BootView(model: model, problem: nil, quit: quit, confirm: confirm)
            case .keyStoreWaiting: BootView(model: model, problem: nil, waiting: true, quit: quit, confirm: confirm)
            case .problem(let state): BootView(model: model, problem: state, quit: quit, confirm: confirm)
            case .setPassword: EmptyView() // The macOS keychain always takes the key, so this never appears here.
            case .locked: LockPage(model: model)
            case .needsRestart: BootView(model: model, problem: .needsRestart, quit: quit, confirm: confirm)
            case .restorePending: RestorePendingPage(model: model, quit: quit)
            case .welcome: WelcomeView(model: model)
            case .shell: Shell(model: model, registry: registry, sessions: stores.sessions, samples: samples)
            }
        }
        .onChange(of: model.lock.locked) { _, locked in
            if locked { security?.cancel() }
        }
        .sheet(
            isPresented: Binding(get: {
                model.boot != .needsRestart && (model.restore.snapshot.step != nil || model.cloud.snapshot.sheet != nil ||
                    (!model.lock.locked && (security?.sheet != nil ||
                        (!model.restorePending && model.cloud.snapshot.showRecoveryReminder && SecurityModel.canShowRecovery(model.lock)))))
            }, set: { shown in
                if !shown {
                    if model.cloud.snapshot.sheet != nil { model.cloud.close() }
                    else if model.restore.snapshot.step != nil { model.restore.close() }
                    else {
                        model.cloud.hideRecoveryReminder()
                        security?.cancel()
                    }
                }
            })
        ) {
            if let sheet = model.cloud.snapshot.sheet {
                switch sheet {
                case .login: CloudLoginSheet(store: model.cloud)
                case .addDevice: AddDeviceSheet(store: model.cloud)
                case .restore: CloudRestoreSheet(store: model.cloud, flow: model.restore)
                case .delete(let backup): CloudDeleteSheet(store: model.cloud, backup: backup)
                }
            } else if model.restore.snapshot.cloudBackup != nil && (model.restore.snapshot.step == .checking || model.restore.snapshot.step == .words) {
                CloudRestoreSheet(store: model.cloud, flow: model.restore)
            } else if model.restore.snapshot.step != nil {
                RestoreSheet(flow: model.restore)
            } else if let security, let sheet = security.sheet {
                SecuritySheet(model: security, sheet: sheet)
            } else if !model.restorePending && model.cloud.snapshot.showRecoveryReminder {
                ConfirmDialog(title: L("ui-recovery-reminder"), description: L("ui-recovery-reminder-note"),
                              action: L("ui-recovery-reminder-show"), danger: false, identifier: "recovery-reminder",
                              cancelTitle: L("ui-sec-later"), cancel: { model.cloud.hideRecoveryReminder() }) {
                    let security = SecurityModel(app: model, saver: saver)
                    security.open(.recovery)
                    self.security = security
                    model.cloud.hideRecoveryReminder()
                }
                .onAppear { model.cloud.recoveryReminderShown() }
            }
        }
        .environment(model)
        .environment(stores.pins)
        .environment(stores.activity)
        .environment(stores.sessions)
        .environment(stores.files)
        .environment(stores.documents)
        .environment(stores.hosts)
        .environment(stores.editor)
        .environment(stores.importer)
        .environment(stores.keys)
        .environment(stores.prompts)
        .environment(stores.forwards)
        .environment(stores.commands)
        .environment(stores.transfers)
        .environment(stores.monitor)
        .environment(stores.ai)
        .environment(stores.containers)
        .environment(stores.processes)
        .environment(stores.costs)
        .environment(stores.plugins)
        .modifier(MotionSetting())
    }
}

struct MotionSetting: ViewModifier {
    @Environment(SettingsStore.self) private var settings

    func body(content: Content) -> some View {
        let preference = settings.snapshot.reduceMotion
        content.transformEnvironment(\._accessibilityReduceMotion) { $0 = effectiveMotion(preference: preference, system: $0) }
    }
}
