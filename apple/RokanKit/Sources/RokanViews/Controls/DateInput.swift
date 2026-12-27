// A date can be typed or picked from a month. The core names the days and judges the text; the calendar only walks through
// its months. A step that leaves the six weeks shown is taken in the month next to it, which shows the current day too.
// The popover would send Escape to its own dismissal, which leaves the focus nowhere, so the calendar answers it first.
import RokanCore
import RokanKit
import SwiftUI

struct DateInput: View {
    let label: String
    @Binding var text: String
    let identifier: String
    var error: String?
    var showsLabel = true
    var showsError = true
    var compact = false
    var commit: @MainActor () -> Void = {}
    @Environment(SettingsStore.self) private var settings
    @State private var open = false
    @FocusState private var button: Bool

    var body: some View {
        TextInput(label: label, text: $text, identifier: identifier, error: error, placeholder: L("ui-date-placeholder"),
                  showsLabel: showsLabel, showsError: showsError, compact: compact, accessory: AnyView(calendar), commit: commit)
        .rokanPopover(isPresented: $open) {
            CalendarPanel(date: text, identifier: identifier) { day in
                if let day {
                    text = day
                    commit()
                }
                open = false
                button = true
            }
        }
    }

    private var calendar: some View {
        let metrics = settings.theme.metrics
        return Button { open.toggle() } label: {
            Image(icon: .calendarBlank).glyph(CGFloat(compact ? metrics.iconSmall : metrics.icon))
                .foregroundStyle(settings.theme.color(.icon))
                .frame(width: CGFloat(metrics.h24), height: CGFloat(compact ? metrics.h20 : metrics.h24))
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(interactions: .activate)
        .focused($button)
        .accessibilityLabel(L("ui-date-calendar"))
        .accessibilityIdentifier("\(identifier)-calendar")
        .rokanTooltip(L("ui-date-calendar"))
    }
}

private struct CalendarPanel: View {
    let identifier: String
    let close: @MainActor (String?) -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var page: CalendarPage
    @FocusState private var focused: Bool

    init(date: String, identifier: String, close: @escaping @MainActor (String?) -> Void) {
        self.identifier = identifier
        self.close = close
        _page = State(initialValue: CalendarPage(date: date))
    }

    var body: some View {
        let theme = settings.theme
        VStack(spacing: theme.spacing(1)) {
            HStack(spacing: 0) {
                IconButton(symbol: .arrowLeft, label: L("ui-date-previous-month"), size: .inline, action: { page.turn(-1) },
                           identifier: "\(identifier)-previous")
                Text(page.month.title).font(Font(theme.font(.body, weight: .medium))).foregroundStyle(theme.color(.textEmphasis))
                    .frame(maxWidth: .infinity)
                    .accessibilityIdentifier("\(identifier)-month")
                IconButton(symbol: .arrowRight, label: L("ui-date-next-month"), size: .inline, action: { page.turn(1) },
                           identifier: "\(identifier)-next")
            }
            grid
        }
        .padding(theme.spacing(1))
        .onExitCommand { close(nil) }
    }

    private var grid: some View {
        let theme = settings.theme
        let side = CGFloat(theme.metrics.h28)
        return VStack(spacing: 0) {
            HStack(spacing: 0) {
                ForEach(page.month.weekdays.indices, id: \.self) { index in
                    Text(page.month.weekdays[index]).font(Font(theme.font(.small))).foregroundStyle(theme.color(.textTertiary))
                        .frame(width: side, height: side)
                }
            }
            ForEach(0..<page.month.days.count / 7, id: \.self) { week in
                HStack(spacing: 0) {
                    ForEach(page.month.days[week * 7..<week * 7 + 7], id: \.date) { day in
                        CalendarCell(day: day, selected: day.date == page.day) { close(day.date) }
                            .accessibilityIdentifier("\(identifier)-\(day.date)")
                    }
                }
            }
        }
        .focusable(interactions: .edit).focused($focused).focusEffectDisabled()
        .task { focused = true }
        .onKeyPress(keys: [.upArrow, .downArrow, .leftArrow, .rightArrow, .pageUp, .pageDown, .return]) { press in
            switch press.key {
            case .upArrow: page.step(-7)
            case .downArrow: page.step(7)
            case .leftArrow: page.step(-1)
            case .rightArrow: page.step(1)
            case .pageUp: page.turn(-1)
            case .pageDown: page.turn(1)
            default: close(page.day)
            }
            return .handled
        }
    }
}

struct CalendarPage {
    private(set) var month: CalendarMonth
    private(set) var day: String
    private var place: (year: Int16, month: Int8)

    init(date: String) {
        let place = calendarPlace(text: date)
        self.place = (place.year, place.month)
        month = calendarMonth(year: place.year, month: place.month)
        day = place.date
    }

    mutating func step(_ days: Int) {
        let month = month
        guard let index = month.days.firstIndex(where: { $0.date == day }) else { return }
        guard month.days.indices.contains(index + days) else {
            let before = month.title
            show(days < 0 ? -1 : 1)
            if self.month.title != before { step(days) }
            return
        }
        let next = month.days[index + days]
        day = next.date
        if !next.inside { show(days < 0 ? -1 : 1) }
    }

    mutating func turn(_ months: Int8) {
        let number = month.days.first { $0.date == day }?.text
        show(months)
        let inside = month.days.filter(\.inside)
        day = (inside.first { $0.text == number } ?? inside[inside.count - 1]).date
    }

    private mutating func show(_ months: Int8) {
        let next = place.month + months
        place = (place.year + (next < 1 ? -1 : next > 12 ? 1 : 0), (next + 11) % 12 + 1)
        month = calendarMonth(year: place.year, month: place.month)
    }
}

private struct CalendarCell: View {
    let day: CalendarDay
    let selected: Bool
    let pick: @MainActor () -> Void
    @Environment(SettingsStore.self) private var settings
    @State private var hovering = false

    var body: some View {
        let theme = settings.theme
        let side = CGFloat(theme.metrics.h28)
        let shape = RoundedRectangle(cornerRadius: CGFloat(theme.metrics.radius))
        Button(action: pick) {
            Text(day.text).font(Font(theme.font(.body, weight: selected ? .medium : .regular))).numeric()
                .foregroundStyle(theme.color(selected ? .textEmphasis : day.inside ? .text : .textTertiary))
                .frame(width: side, height: side)
                .background(shape.fill(selected ? theme.color(.selectionNav) : hovering ? theme.color(.hoverRow) : .clear))
                .overlay { if day.today { shape.strokeBorder(theme.color(.border), lineWidth: CGFloat(theme.metrics.separator)) } }
                .contentShape(shape)
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .accessibilityLabel(day.date)
        .accessibilityAddTraits(selected ? .isSelected : [])
    }
}
