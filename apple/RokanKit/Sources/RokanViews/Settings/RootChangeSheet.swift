// Keep export optional and offer it only after the new master key is installed.
import RokanCore
import RokanKit
import SwiftUI

struct RootChangeSheet: View {
    let security: SecurityModel
    let close: () -> Void
    let export: () -> Void

    var body: some View {
        let recovery = security.recovery
        Group {
            if let outcome = recovery.rootOutcome {
                FormDialog(title: L("ui-root-change-title"), close: { close() }) {
                    switch outcome {
                    case .complete:
                        Text(L("ui-root-change-complete"))
                    case .markFailed:
                        Text(L("ui-root-change-mark-failed"))
                        ActionButton(
                            "ui-root-change-retry", icon: nil, identifier: "root-change-retry",
                            busy: recovery.pending == .saved, error: recovery.error(.saved)
                        ) {
                            Task { _ = await recovery.markSaved() }
                        }
                    }
                } actions: {
                    Button(L("ui-recovery-close"), action: close)
                        .buttonStyle(RokanButtonStyle(kind: .text))
                    Spacer()
                    Button(L("ui-root-change-export"), action: export)
                        .buttonStyle(RokanButtonStyle(kind: .primary))
                }
            } else {
                RecoveryKeySheet(recovery: recovery, close: cancel, markSaved: recovery.confirmRoot)
                    .onExitCommand(perform: cancel)
            }
        }
        .interactiveDismissDisabled(recovery.confirmingRoot)
        .accessibilityIdentifier("sheet-root-change")
    }

    private func cancel() {
        guard !security.recovery.confirmingRoot else { return }
        security.recovery.close()
        close()
    }
}
