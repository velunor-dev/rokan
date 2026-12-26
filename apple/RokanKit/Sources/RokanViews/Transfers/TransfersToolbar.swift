// Transfer controls. Measure a hidden full row without the error so message length cannot
// change the page's minimum width. Pass the displayed bulk action to TransfersPageModel.
import RokanCore
import RokanKit
import SwiftUI

struct TransfersToolbar: View {
    let model: TransfersPageModel
    let measured: @MainActor (CGFloat) -> Void
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        row(error: model.status.error)
            .background {
                row(error: nil)
                    .fixedSize()
                    .hidden()
                    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { measured($0) }
            }
    }

    private func row(error: String?) -> some View {
        let theme = settings.theme
        let snapshot = model.store.snapshot
        let model = model
        let bulk = model.bulk
        let parallel = TransfersPageModel.parallelChoices.map {
            Choice(
                value: "\($0)", title: labelCount(id: "ui-transfers-parallel-n", n: $0), identifier: "transfers-parallel-\($0)"
            )
        }
        let rates = TransfersPageModel.rateChoices.map {
            Choice(
                value: "\($0)", title: transferRateText(rate: $0),
                identifier: "transfers-rate-\($0)"
            )
        }
        return HStack(spacing: theme.spacing(2)) {
            Text(L("ui-nav-transfers"))
                .font(Font(theme.font(.title)))
                .foregroundStyle(theme.color(.textEmphasis))
                .lineLimit(1)
                .fixedSize()
                .accessibilityIdentifier("transfers-title")
            let summary = snapshot.toolbarSummary
            Text(summary)
                .font(Font(theme.font(.small))).numeric()
                .foregroundStyle(theme.color(.textSecondary))
                .lineLimit(1)
                .rokanTooltip(summary, when: .truncated)
                .accessibilityIdentifier("transfers-summary")
            if let error {
                ErrorText(text: error)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .rokanTooltip(error, when: .truncated)
                    .accessibilityIdentifier("transfers-error")
            }
            Spacer(minLength: theme.spacing(2))
            Dropdown(
                titleID: "ui-transfers-parallel", identifier: "transfers-parallel", choices: parallel, selected: "\(snapshot.parallel)"
            ) { value in
                guard let files = TransfersPageModel.parallelChoices.first(where: { "\($0)" == value }) else { return }
                Task { await model.setParallel(files) }
            }
            .fixedSize()
            Dropdown(titleID: "ui-transfers-rate", identifier: "transfers-rate", choices: rates, selected: "\(snapshot.rate)") { value in
                guard let megabytes = TransfersPageModel.rateChoices.first(where: { "\($0)" == value }) else { return }
                Task { await model.setRate(megabytes) }
            }
            .fixedSize()
            ActionButton(
                bulk.resume ? "ui-transfers-resume-all" : "ui-transfers-pause-all", icon: nil,
                identifier: "transfers-bulk", busy: false, error: nil
            ) {
                model.performBulk(bulk)
            }
            .buttonStyle(RokanButtonStyle(kind: .secondary))
            .disabled(!bulk.enabled)
            ActionButton(
                "ui-transfers-clear-finished", icon: nil, identifier: "transfers-clear-finished", busy: false, error: nil
            ) {
                model.store.clearFinished()
            }
            .buttonStyle(RokanButtonStyle(kind: .text))
            .disabled(snapshot.done == 0)
        }
        .padding(.horizontal, theme.spacing(3))
        .frame(height: CGFloat(theme.metrics.h44))
    }
}
