// Sections of labels and values in a dialog. All sections share one column of labels, at least labelWidth wide.
// A label that repeats the one above it is not drawn, but a screen reader still reads it with its row. The tail, a control,
// stands behind the last value.
import RokanKit
import SwiftUI

struct Fact {
    let label: String
    let text: String
    var unit: String?
    var note: String?
    var mono = false
    var warn = false
    var dot: DotState?
}

struct FactSection {
    var title: String?
    let facts: [Fact]
}

struct FactSections: View {
    let sections: [FactSection]
    var labelWidth: CGFloat = 0
    var tail: AnyView?
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: theme.spacing(2), verticalSpacing: theme.spacing(1)) {
            ForEach(sections.indices, id: \.self) { index in
                let section = sections[index]
                if index > 0 {
                    theme.color(.separator).frame(height: CGFloat(theme.metrics.separator))
                        .gridCellUnsizedAxes(.horizontal).padding(.vertical, theme.spacing(1))
                }
                if let title = section.title {
                    Text(verbatim: title).font(Font(theme.font(.body, weight: .semibold))).foregroundStyle(theme.color(.textEmphasis))
                        .accessibilityAddTraits(.isHeader)
                }
                ForEach(section.facts.indices, id: \.self) { index in
                    let fact = section.facts[index]
                    let tail = tail.flatMap { index == section.facts.count - 1 ? $0 : nil }
                    let repeated = index > 0 && section.facts[index - 1].label == fact.label
                    GridRow {
                        Text(verbatim: fact.label).foregroundStyle(repeated ? .clear : theme.color(.textTertiary))
                            .frame(minWidth: labelWidth, alignment: .leading)
                        HStack(alignment: .firstTextBaseline, spacing: theme.spacing(1)) {
                            FactValue(fact: fact)
                            tail
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .accessibilityElement(children: tail == nil ? .combine : .contain)
                }
            }
        }
        .font(Font(theme.font(.body)))
    }
}

struct FactValue: View {
    let fact: Fact
    @Environment(SettingsStore.self) private var settings

    var body: some View {
        let theme = settings.theme
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .firstTextBaseline, spacing: theme.spacing(0)) {
                if let dot = fact.dot { StatusDot(state: dot).padding(.trailing, theme.spacing(0)).accessibilityHidden(true) }
                Text(verbatim: fact.text).font(Font(theme.font(fact.mono ? .mono : .body)))
                    .foregroundStyle(theme.color(fact.warn ? .statusWarn : .text)).textSelection(.enabled)
                if let unit = fact.unit { quiet(unit) }
            }
            if let note = fact.note { quiet(note) }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func quiet(_ text: String) -> some View {
        Text(verbatim: text).font(Font(settings.theme.font(.small))).foregroundStyle(settings.theme.color(.textTertiary))
    }
}
