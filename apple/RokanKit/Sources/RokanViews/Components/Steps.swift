// A step with a deadline shows the time left at `now` in place of its detail, or below it where the caller words the
// time itself. The caller supplies the clock.
import RokanCore
import RokanKit
import SwiftUI

struct StepList: View {
    let steps: [OrderStep]
    let now: Date
    var countdown: ((UInt64) -> String)?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        VStack(alignment: .leading, spacing: settings.theme.spacing(3)) {
            ForEach(steps.indices, id: \.self) { row(steps[$0]) }
        }
    }

    private func lines(_ step: OrderStep) -> [String] {
        guard let deadline = step.deadline else { return [step.detail].compactMap(\.self) }
        let left = max(0, Int64(clamping: deadline) - Int64(now.timeIntervalSince1970))
        if let countdown { return [step.detail, countdown(UInt64(left))].compactMap(\.self) }
        return [L("ui-issue-remaining", ["minutes": String(left / 60), "seconds": String(left % 60)])]
    }

    private func row(_ step: OrderStep) -> some View {
        let theme = settings.theme
        let mark = step.mark
        return HStack(alignment: .top, spacing: theme.spacing(2)) {
            Group {
                switch mark {
                case .complete: Image(icon: .check).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.statusOk))
                case .running: Spinner()
                case .next: Image(icon: .circle).glyph(CGFloat(theme.metrics.iconSmall))
                case .failed: Image(icon: .warning).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(.textAlert))
                }
            }.frame(width: CGFloat(theme.metrics.h20)).accessibilityHidden(true)
            VStack(alignment: .leading, spacing: theme.spacing(0)) {
                Text(verbatim: step.title).foregroundStyle(theme.color(mark == .next ? .textTertiary : .text))
                ForEach(lines(step), id: \.self) { line in
                    Text(verbatim: line).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }.accessibilityElement(children: .combine)
            .accessibilityValue(L(mark == .complete ? "ui-issue-ok" : mark == .failed ? "ui-failed" :
                                  mark == .running ? "ui-issue-running" : "ui-issue-next-step"))
    }
}
