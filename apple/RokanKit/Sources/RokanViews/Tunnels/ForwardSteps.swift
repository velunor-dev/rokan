// The steps of a change to two servers and how it ended. The clock only counts down to a step's deadline. A deletion that
// is done but has something to say ends as a failure whose steps are all complete, and is not drawn as one.
import RokanCore
import RokanKit
import SwiftUI

struct ForwardProgress: View {
    let steps: [OrderStep]
    let slow: TunnelWait?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let end = steps.compactMap(\.deadline).max().map { Date(timeIntervalSince1970: Double($0)) }
        SecondClock(end: end ?? .distantPast) { StepList(steps: steps, now: $0, countdown: tunnelCountdown) }
        if let slow {
            let theme = settings.theme
            ForwardHeadline(text: slow.title, icon: .warning, color: .statusWarn)
            Text(verbatim: slow.hint).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                .fixedSize(horizontal: false, vertical: true)
            FactSections(sections: [FactSection(facts: slow.facts.map { Fact(label: $0.label, text: $0.text, mono: true) })],
                         labelWidth: 2 * CGFloat(theme.metrics.h40))
        }
    }
}

struct ForwardFailure: View {
    let steps: [OrderStep]
    let failure: OrderFailure
    let left: [String]

    var body: some View {
        let done = steps.allSatisfy { $0.mark == .complete }
        ForwardHeadline(text: failure.title, icon: done ? .check : .warning, color: done ? .statusOk : .textAlert)
        StepList(steps: steps, now: .now)
        if let detail = failure.detail { PanelOutput(text: detail) }
        ForEach(left, id: \.self) { sentence in
            Text(verbatim: sentence).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }
}

struct ForwardResult: View {
    let title: String
    let preview: String?
    let facts: [TunnelFact]
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        ForwardHeadline(text: title, icon: .check, color: .statusOk)
        if let preview { TunnelPreview(text: preview) }
        FactSections(sections: [FactSection(facts: facts.map { Fact(label: $0.label, text: $0.text, dot: $0.good ? .ok : nil) })],
                     labelWidth: 2 * CGFloat(settings.theme.metrics.h40))
    }
}

private struct ForwardHeadline: View {
    let text: String
    let icon: Icon
    let color: ThemeColorName
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
            Image(icon: icon).glyph(CGFloat(theme.metrics.icon)).foregroundStyle(theme.color(color)).accessibilityHidden(true)
                .alignmentGuide(.firstTextBaseline) { $0[.bottom] - theme.spacing(0) / 2 }
            Text(verbatim: text).foregroundStyle(theme.color(color == .statusOk ? .textEmphasis : color))
                .fixedSize(horizontal: false, vertical: true)
        }
        .font(Font(theme.font(.body)))
        .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
    }
}
